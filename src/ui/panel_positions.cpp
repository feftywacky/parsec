#include <imgui.h>

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <iterator>

#include "exec/rounder.hpp"
#include "portfolio/collateral.hpp"
#include "portfolio/order_preview.hpp"
#include "portfolio/pnl.hpp"
#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/order_label.hpp"
#include "ui/panels.hpp"
#include "ui/position_levels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

const ImVec4& signed_color(int64_t value) noexcept {
    return value >= 0 ? kColorBid : kColorAsk;
}

// What a row needs beyond pc_position, resolved once so its cells and its actions (close,
// TP/SL) agree on the price, the precision and the coin.
struct RowView {
    const char* coin{"--"};
    uint8_t sz_decimals{};  // this row's asset, not the selected instrument's
    uint32_t max_leverage{};
    Qty abs_size{};
    Px mark{};
    bool mark_is_live{};  // from the selected instrument's feed rather than the snapshot
    Usd unrealized{};
    int32_t roe_bps{};
    Px liq_px{};
    bool liq_is_estimate{};
};

RowView resolve_row(const PanelContext& ctx, const portfolio::Position& row) noexcept {
    const pc_position& p = row.value;
    RowView view{};
    view.abs_size = p.szi < 0 ? -p.szi : p.szi;
    const AssetLabel label = lookup_asset(ctx.universe, row.asset, ctx.sz_decimals);
    view.coin = label.coin;
    view.sz_decimals = label.sz_decimals;
    view.max_leverage = label.max_leverage;

    // The mark the venue valued this row at (position_value = mark * |size|), which keeps the
    // row's Mark, Value and PnL consistent with each other.
    if (view.abs_size > 0 && p.position_value != 0) {
        const Usd value = p.position_value < 0 ? -p.position_value : p.position_value;
        view.mark = static_cast<Px>(static_cast<__int128>(value) * kScale / view.abs_size);
    }
    view.unrealized = p.unrealized_pnl;
    view.roe_bps = p.roe_bps;
    // The selected instrument has a live mark, fresher than the account snapshot, so its
    // P&L moves with the market instead of stepping every few seconds.
    if (row.asset == ctx.instrument.asset && ctx.instrument.ctx.mark_px() > 0) {
        view.mark = ctx.instrument.ctx.mark_px();
        view.mark_is_live = true;
        if (p.entry_px > 0) {
            view.unrealized = portfolio::unrealized_pnl(p.szi, p.entry_px, view.mark);
            view.roe_bps = portfolio::roe_bps(view.unrealized, p.margin_used);
        }
    }
    view.liq_px = liquidation_px(p, ctx.portfolio, view.max_leverage, &view.liq_is_estimate);
    return view;
}

// How a trigger field is read: a price, or a percentage move of the POSITION, leverage
// included -- "10%" on a 10x position is a 1% move in the coin.
enum class TpSlUnit : uint8_t { Price, Pct };
// How a size field is read: a share of the position, or coins.
enum class SizeUnit : uint8_t { Pct, Coin };

struct LegFields {
    char px[32]{};
    TpSlUnit unit{TpSlUnit::Price};
    char sz[32]{};  // blank: the whole position
    SizeUnit sz_unit{SizeUnit::Pct};
};

// The TP/SL dialog's fields, and the line under the table saying what was last sent. The
// dialog is keyed by asset, so a snapshot reordering the rows cannot re-point it.
struct PanelState {
    uint32_t tpsl_asset{PC_ASSET_NONE};
    LegFields tp, sl;
    bool limit{};  // legs rest as limit orders at their trigger instead of firing at market
    char note[160]{};
    uint64_t note_ms{};
    bool note_error{};
};
PanelState g_state;

void set_note(const char* text, bool error, uint64_t now_ms) noexcept {
    std::snprintf(g_state.note, sizeof(g_state.note), "%s", text);
    g_state.note_error = error;
    g_state.note_ms = now_ms;
    event_store().note_local(text, error ? 2 : 0);
}

// Queues a command and says so under the table. "Sent" means it left this panel, not that
// the venue accepted it: acks and rejections show in Open Orders and Status.
void send(PanelContext& ctx, const app::UiCommand& command, const char* what) {
    const bool queued = ctx.bridge.push_command(command);
    char note[160];
    std::snprintf(note, sizeof(note), "%s%s",
                  queued ? "Sent: " : "Not sent, the command queue is full: ", what);
    set_note(note, !queued, ctx.now_ms);
}

// Closes a position at market: a reduce-only IOC for its whole size, priced through the mark
// by the standard slippage cap. Being reduce-only, a stale size cannot open the other way.
void submit_close(PanelContext& ctx, const portfolio::Position& row, const RowView& view) {
    const exec::AssetPrecision precision{view.sz_decimals};
    const Side side = row.value.szi > 0 ? Side::Sell : Side::Buy;
    const Qty sz = exec::Rounder::round_sz(view.abs_size, precision);
    if (view.mark <= 0 || sz <= 0) {
        set_note(view.mark <= 0 ? "Close not sent: no mark price for this coin yet"
                                : "Close not sent: position rounds to zero size",
                 true, ctx.now_ms);
        return;
    }
    app::UiCommand command{};
    command.kind = app::UiCommandKind::PlaceOrder;
    command.asset = row.asset;
    command.order.grouping = PC_GROUP_NA;
    command.order.n_orders = 1;
    pc_order& order = command.order.orders[0];
    order.asset = row.asset;
    order.is_buy = side == Side::Buy ? 1 : 0;
    order.reduce_only = 1;
    order.tif = PC_TIF_IOC;
    order.tpsl = PC_TPSL_NONE;
    order.limit_px = exec::Rounder::marketable_px(view.mark, side, precision);
    order.sz = sz;

    char qty[32], what[96];
    std::snprintf(what, sizeof(what), "close %s %s at market",
                  format_qty(sz, view.sz_decimals, qty, sizeof(qty)), view.coin);
    send(ctx, command, what);
}

// A leg's size from its field. Blank means the whole position.
Qty resolve_leg_size(const LegFields& f, Qty abs_size, exec::AssetPrecision precision,
                     const char** error) noexcept {
    *error = nullptr;
    if (f.sz[0] == '\0')
        return abs_size;
    const bool pct = f.sz_unit == SizeUnit::Pct;
    Qty value = 0;
    if (!parse_fixed(f.sz, &value) || value <= 0) {
        *error = pct ? "size percent must be positive" : "size must be positive";
        return 0;
    }
    if (pct ? value > 100 * kScale : value > abs_size) {
        *error =
            pct ? "size cannot exceed 100% of the position" : "size is larger than the position";
        return 0;
    }
    if (pct)
        value = static_cast<Qty>(static_cast<__int128>(abs_size) * value / (100 * kScale));
    const Qty sz = exec::Rounder::round_sz(value, precision);
    if (sz <= 0)
        *error = "size rounds to zero at this coin's precision";
    return std::max<Qty>(sz, 0);
}

// One resolved TP or SL leg for an existing position.
struct PositionLeg {
    bool present{};  // something was typed
    bool valid{};
    Px trigger{};
    Qty sz{};
    bool full_size{};   // `sz` is the whole position
    Usd pnl{};          // realized on `sz` if the leg fills at its trigger
    int64_t roe_1e8{};  // that move as the position sees it, leverage included
    const char* error{};
};

// Reads a typed trigger in the field's unit. A percentage is measured from the position's entry
// price; which side the trigger may sit on is decided by the mark, because that is the venue's
// rule. So a stop can sit above a long's entry once the price has moved past it, locking in
// profit.
PositionLeg resolve_leg(const LegFields& f, bool is_tp, const pc_position& p, Qty abs_size, Px mark,
                        exec::AssetPrecision precision) noexcept {
    PositionLeg leg{};
    if (f.px[0] == '\0')
        return leg;
    leg.present = true;
    if (p.entry_px <= 0) {
        leg.error = "no entry price on this position yet";
        return leg;
    }
    const bool is_long = p.szi > 0;
    // A long takes profit above the price and stops out below it; a short is the mirror.
    const bool above_entry = is_long == is_tp;
    const uint32_t leverage = p.leverage > 0 ? p.leverage : 1;

    Px raw = 0;
    if (f.unit == TpSlUnit::Pct) {
        Px pct = 0;
        if (!parse_fixed(f.px, &pct) || pct <= 0) {
            leg.error = "percent must be a positive number";
            return leg;
        }
        // The position moves `leverage` times as far as the coin does.
        const Px delta = static_cast<Px>(static_cast<__int128>(p.entry_px) * pct /
                                         (static_cast<__int128>(100) * kScale * leverage));
        raw = above_entry ? p.entry_px + delta : p.entry_px - delta;
        if (raw <= 0) {
            leg.error = "percent is larger than the whole position";
            return leg;
        }
    } else if (!parse_fixed(f.px, &raw) || raw <= 0) {
        leg.error = "trigger must be a positive price";
        return leg;
    }
    // The closing order's side decides which tick the trigger rounds to.
    leg.trigger = exec::Rounder::round_px(raw, is_long ? Side::Sell : Side::Buy, precision);
    if (leg.trigger <= 0) {
        leg.error = "trigger rounds to zero at this tick size";
        return leg;
    }
    // A trigger on the wrong side of the current price would fire the moment it is placed.
    // Checked after rounding, which can push it a tick across. Without a mark yet, the entry
    // price stands in.
    const Px current = mark > 0 ? mark : p.entry_px;
    if (above_entry ? leg.trigger <= current : leg.trigger >= current) {
        if (mark > 0)
            leg.error = above_entry ? (is_tp ? "take profit must be above the mark price"
                                             : "stop loss must be above the mark price")
                                    : (is_tp ? "take profit must be below the mark price"
                                             : "stop loss must be below the mark price");
        else
            leg.error = "no mark price for this coin yet";
        return leg;
    }
    leg.sz = resolve_leg_size(f, abs_size, precision, &leg.error);
    if (leg.error != nullptr)
        return leg;
    leg.full_size = leg.sz >= abs_size;
    // For the slice this leg closes, not the whole position.
    leg.pnl = notional(is_long ? leg.trigger - p.entry_px : p.entry_px - leg.trigger, leg.sz);
    const int64_t move =
        static_cast<int64_t>(static_cast<__int128>(leg.trigger - p.entry_px) * kScale / p.entry_px);
    leg.roe_1e8 = portfolio::roe_from_price_move(is_long ? move : -move, leverage);
    leg.valid = true;
    return leg;
}

// Attaches TP/SL legs to a position as reduce-only triggers on its closing side. Legs that
// all cover the whole position go as `positionTpsl`, which has the venue keep their size in
// step with the position. A partial leg is an ordinary trigger and goes ungrouped, or the
// venue would resize it to the whole position.
void submit_tpsl(PanelContext& ctx, const portfolio::Position& row, const RowView& view,
                 const PositionLeg& tp, const PositionLeg& sl, bool limit) {
    const exec::AssetPrecision precision{view.sz_decimals};
    const Side close_side = row.value.szi > 0 ? Side::Sell : Side::Buy;
    app::UiCommand command{};
    command.kind = app::UiCommandKind::PlaceOrder;
    command.asset = row.asset;
    pc_order_req& req = command.order;
    req.grouping = (!tp.valid || tp.full_size) && (!sl.valid || sl.full_size)
                       ? PC_GROUP_POSITION_TPSL
                       : PC_GROUP_NA;
    char what[128] = "";
    for (const PositionLeg* leg : {&tp, &sl}) {
        if (!leg->valid || leg->sz <= 0)
            continue;
        pc_order& child = req.orders[req.n_orders++];
        child.asset = row.asset;
        child.is_buy = close_side == Side::Buy ? 1 : 0;
        child.reduce_only = 1;
        child.tif = PC_TIF_GTC;
        child.tpsl = leg == &tp ? PC_TPSL_TP : PC_TPSL_SL;
        child.trigger_px = leg->trigger;
        child.is_market_trigger = limit ? 0 : 1;
        // A limit leg rests at its trigger. A market trigger's limit price is the venue's
        // slippage bound once it fires, so it is padded like a close: at the trigger itself
        // a stop could not fill in the fast market it exists for.
        child.limit_px = limit ? leg->trigger
                               : exec::Rounder::marketable_px(leg->trigger, close_side, precision);
        child.sz = leg->sz;

        char qty[32];
        const size_t used = std::strlen(what);
        std::snprintf(what + used, sizeof(what) - used, "%s%s %s", used > 0 ? " + " : "",
                      leg == &tp ? "take profit" : "stop loss",
                      format_qty(leg->sz, view.sz_decimals, qty, sizeof(qty)));
    }
    if (req.n_orders == 0) {
        set_note("TP/SL not sent: nothing to place", true, ctx.now_ms);
        return;
    }
    const size_t used = std::strlen(what);
    std::snprintf(what + used, sizeof(what) - used, " on %s", view.coin);
    send(ctx, command, what);
}

struct Column {
    const char* name;
    // The widest text the column is laid out for. Widths are set from these once, not from
    // what happens to be in the rows, so a figure that grows is not cut off and one that
    // changes moves nothing.
    const char* widest;
    const char* tooltip;  // for a column that means something narrower than its name
};
constexpr Column kColumns[] = {
    {"Market", "FARTCOIN 20x isolated", nullptr},
    {"Size", "-00000000.00 FARTCOIN", nullptr},
    {"Position Value", "$00,000,000.00", nullptr},
    {"Entry Price", "0000000.000", nullptr},
    {"Mark Price", "0000000.000", nullptr},
    {"PnL (ROE %)", "-$000,000.00 (-000.00%)",
     "Unrealized, at the venue's mark price. ROE is that P&L over the margin\n"
     "behind the position."},
    {"Realized PnL", "-$000,000.00",
     "Closed P&L net of fees since this position opened, from the fill\n"
     "history held here. Not lifetime."},
    {"Liq. Price", "0000000.000 est",
     "The venue's liquidation price, or this client's own estimate (marked\n"
     "'est') until the venue publishes one."},
    {"Margin", "$0,000,000.00",
     "The venue's margin requirement at the current mark, so it moves with the\n"
     "price and includes open P&L. The Cost column is the cash put in."},
    {"Cost", "$0,000,000.00",
     "The USDC posted to open the position: entry price x size / leverage.\n"
     "Approximate if it was built at more than one leverage setting or topped\n"
     "up with isolated margin."},
    {"Funding", "-$00,000.00",
     "Funding settled on this position since it opened, as P&L: positive is\n"
     "funding received, negative is funding paid."},
    {"", nullptr, nullptr},  // the Close and TP/SL buttons
};

// The TP/SL dialog's fields for one leg. Returns the leg as the fields stand after this
// frame's input: what the preview line shows is what Place submits.
PositionLeg draw_leg(const char* label, LegFields& f, bool is_tp, const pc_position& p,
                     const RowView& view) {
    const exec::AssetPrecision precision{view.sz_decimals};
    ImGui::PushID(label);
    ImGui::SetNextItemWidth(120.0F);
    ImGui::InputText("##px", f.px, sizeof(f.px));
    ImGui::SameLine();
    ImGui::SetNextItemWidth(70.0F);
    // Changing a field's unit rewrites its text to the same value in the new unit, so "5" is
    // never silently reread as a $5 trigger or as 5%.
    if (ImGui::BeginCombo("##unit", f.unit == TpSlUnit::Pct ? "%" : "price")) {
        for (const TpSlUnit unit : {TpSlUnit::Price, TpSlUnit::Pct}) {
            if (!ImGui::Selectable(unit == TpSlUnit::Pct ? "%" : "price", f.unit == unit) ||
                f.unit == unit)
                continue;
            const PositionLeg typed = resolve_leg(f, is_tp, p, view.abs_size, view.mark, precision);
            // A percentage has its direction implied (a stop is a loss), so a stop that locks in
            // profit can only be written as a price.
            if (unit == TpSlUnit::Pct && typed.valid &&
                (is_tp ? typed.roe_1e8 <= 0 : typed.roe_1e8 >= 0))
                continue;
            f.unit = unit;
            if (!typed.valid)
                continue;
            if (unit == TpSlUnit::Price) {
                format_px(typed.trigger, view.sz_decimals, f.px, sizeof(f.px));
            } else {
                // Hundredths of a percent; the sign is implied by the leg and the side.
                const int64_t pct_1e2 =
                    (typed.roe_1e8 < 0 ? -typed.roe_1e8 : typed.roe_1e8) / (kScale / 10'000);
                std::snprintf(f.px, sizeof(f.px), "%lld.%02lld",
                              static_cast<long long>(pct_1e2 / 100),
                              static_cast<long long>(pct_1e2 % 100));
            }
        }
        ImGui::EndCombo();
    }
    ImGui::SameLine();
    ImGui::SetNextItemWidth(90.0F);
    ImGui::InputTextWithHint("##sz", "all", f.sz, sizeof(f.sz));
    ImGui::SameLine();
    ImGui::SetNextItemWidth(70.0F);
    if (ImGui::BeginCombo("##sz_unit", f.sz_unit == SizeUnit::Pct ? "%" : view.coin)) {
        for (const SizeUnit unit : {SizeUnit::Pct, SizeUnit::Coin}) {
            if (!ImGui::Selectable(unit == SizeUnit::Pct ? "%" : view.coin, f.sz_unit == unit) ||
                f.sz_unit == unit)
                continue;
            const char* ignored = nullptr;
            const Qty sz = resolve_leg_size(f, view.abs_size, precision, &ignored);
            f.sz_unit = unit;
            if (f.sz[0] == '\0' || sz <= 0)
                continue;  // blank means "all" in either unit
            if (unit == SizeUnit::Coin)
                format_qty(sz, view.sz_decimals, f.sz, sizeof(f.sz));
            else
                std::snprintf(
                    f.sz, sizeof(f.sz), "%lld",
                    static_cast<long long>(static_cast<__int128>(sz) * 100 / view.abs_size));
        }
        ImGui::EndCombo();
    }
    ImGui::SameLine();
    ImGui::TextUnformatted(label);
    ImGui::PopID();

    const PositionLeg leg = resolve_leg(f, is_tp, p, view.abs_size, view.mark, precision);
    if (leg.present && !leg.valid) {
        ImGui::TextColored(kColorAsk, "  %s", leg.error != nullptr ? leg.error : "invalid");
    } else if (leg.valid) {
        char pnl[32], pct[32], trigger[32], sz[32];
        ImGui::TextColored(signed_color(leg.pnl), "  closes %s %s at %s -- %s (%s on margin)",
                           format_qty(leg.sz, view.sz_decimals, sz, sizeof(sz)), view.coin,
                           format_px(leg.trigger, view.sz_decimals, trigger, sizeof(trigger)),
                           format_usd_fine(leg.pnl, pnl, sizeof(pnl)),
                           format_pct(leg.roe_1e8, 2, pct, sizeof(pct)));
    }
    return leg;
}

void draw_tpsl_dialog(PanelContext& ctx, const portfolio::Position& row, const RowView& view) {
    const pc_position& p = row.value;
    char entry[32], size[32];
    ImGui::Text("%s %s -- %s %s, entry %s", view.coin, p.szi > 0 ? "long" : "short",
                format_qty(view.abs_size, view.sz_decimals, size, sizeof(size)), view.coin,
                format_px(p.entry_px, view.sz_decimals, entry, sizeof(entry)));
    ImGui::TextDisabled(
        "Reduce-only triggers. Leave a price blank to skip that leg, a size blank to use\n"
        "the whole position. The dialog stays open, so a scaled exit can be built one\n"
        "tranche at a time. A trigger in %% is a move of the position (leverage included);\n"
        "a size in %% is a share of the position.");
    ImGui::Checkbox("Limit TP/SL", &g_state.limit);
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip(
            "Checked: a triggered leg rests a limit order at its trigger price\n"
            "(no slippage, but it may not fill on a gap).\n"
            "Unchecked: a triggered leg fires a market order.");

    // What already protects this position: its resting reduce-only triggers.
    ImGui::Separator();
    ImGui::TextDisabled("Resting triggers");
    Qty covered_tp = 0, covered_sl = 0;
    bool any_resting = false;
    uint64_t cancel_oid = 0;
    for (size_t k = 0; k < event_store().open_order_count(); ++k) {
        const OrderRow& order = event_store().open_order_at(k);
        if (order.asset != row.asset || !order.is_trigger || order.trigger_px <= 0)
            continue;
        any_resting = true;
        const bool is_tp = order.tpsl == PC_TPSL_TP;
        // A leg placed on the whole position carries no size of its own.
        const Qty covers = order.sz > 0 ? order.sz : view.abs_size;
        if (is_tp)
            covered_tp += covers;
        else if (order.tpsl == PC_TPSL_SL)
            covered_sl += covers;
        char trigger[32], sz[32];
        ImGui::PushID(static_cast<int>(k));
        ImGui::AlignTextToFramePadding();
        ImGui::TextColored(is_tp ? kColorBid : kColorWarning, "%s", is_tp ? "TP" : "SL");
        ImGui::SameLine();
        ImGui::Text("%s   %s %s",
                    format_px(order.trigger_px, view.sz_decimals, trigger, sizeof(trigger)),
                    order_size_text(order, view.sz_decimals, sz, sizeof(sz)),
                    order.sz > 0 ? view.coin : "");
        ImGui::SameLine();
        if (ImGui::SmallButton("Cancel"))
            cancel_oid = order.oid;  // sent after the loop, which is reading the list
        ImGui::PopID();
    }
    if (!any_resting) {
        ImGui::TextDisabled("  none -- this position is unprotected");
    } else {
        char tp[32], sl[32];
        ImGui::TextDisabled("Uncovered: %s %s by take profit, %s %s by stop loss",
                            format_qty(view.abs_size - std::min(covered_tp, view.abs_size),
                                       view.sz_decimals, tp, sizeof(tp)),
                            view.coin,
                            format_qty(view.abs_size - std::min(covered_sl, view.abs_size),
                                       view.sz_decimals, sl, sizeof(sl)),
                            view.coin);
    }
    if (cancel_oid != 0) {
        app::UiCommand command{};
        command.kind = app::UiCommandKind::CancelOrder;
        command.asset = row.asset;
        command.oid = cancel_oid;
        send(ctx, command, "cancel trigger");
    }

    ImGui::Separator();
    const PositionLeg tp = draw_leg("Take profit", g_state.tp, true, p, view);
    const PositionLeg sl = draw_leg("Stop loss", g_state.sl, false, p, view);

    // A stop at or past liquidation never fires: the venue liquidates first.
    if (sl.valid && portfolio::stop_beyond_liquidation(sl.trigger, view.liq_px, p.szi)) {
        char liq[32];
        ImGui::TextColored(kColorWarning,
                           "Stop is past the %sliquidation price %s -- you are liquidated\n"
                           "before it can trigger",
                           view.liq_is_estimate ? "estimated " : "",
                           format_px(view.liq_px, view.sz_decimals, liq, sizeof(liq)));
    }
    // Not blocked: legs can overlap while an exit is being rebuilt, and the venue refuses a
    // reduce-only order that would grow the position. Worth saying, though.
    if (tp.valid && covered_tp + tp.sz > view.abs_size)
        ImGui::TextColored(kColorWarning, "Take profits would total more than the position.");
    if (sl.valid && covered_sl + sl.sz > view.abs_size)
        ImGui::TextColored(kColorWarning, "Stops would total more than the position.");

    ImGui::Separator();
    ImGui::BeginDisabled((!tp.valid && !sl.valid) || (tp.present && !tp.valid) ||
                         (sl.present && !sl.valid));
    if (ImGui::Button("Place")) {
        submit_tpsl(ctx, row, view, tp, sl, g_state.limit);
        // Only the prices are cleared: the next tranche usually keeps the same size.
        g_state.tp.px[0] = '\0';
        g_state.sl.px[0] = '\0';
    }
    ImGui::EndDisabled();
    ImGui::SameLine();
    if (ImGui::Button("Done")) {
        g_state.tpsl_asset = PC_ASSET_NONE;
        ImGui::CloseCurrentPopup();
    }
}

void draw_summary(PanelContext& ctx) {
    Usd unrealized = 0, margin = 0, cost = 0;
    for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
        const portfolio::Position& row = ctx.portfolio.positions[i];
        unrealized += resolve_row(ctx, row).unrealized;
        margin += row.value.margin_used;
        cost += portfolio::position_cost_basis(row.value);
    }
    // Funding is settled cash, so it counts as realized; it is also shown on its own so the
    // total can be checked.
    const RealizedRow& realized = event_store().realized_total();
    const Usd funding = event_store().funding_total();
    const Usd settled = realized.pnl + funding;

    char buf[48];
    // Every figure has a slot of fixed width: these move with each tick, and the strip must
    // not. Aligned to frame padding because it ends in a full-height button.
    const float slot = text_width("-$000,000.00");
    constexpr float kGap = 22.0F;
    ImGui::AlignTextToFramePadding();
    stat("Unrealized", slot, signed_color(unrealized), format_usd(unrealized, buf, sizeof(buf)));
    ImGui::SameLine(0.0F, kGap);
    stat("Realized", slot, signed_color(settled), format_usd_fine(settled, buf, sizeof(buf)));
    if (ImGui::IsItemHovered()) {
        char closed[32], fees[32], paid[32];
        ImGui::SetTooltip(
            "Cash settled over the history held here: everything except open marks.\n\n"
            "Closed P&L %s over %u fills\nFees %s\nFunding %s\nTotal %s\n\n"
            "Fills reach back through the venue's most recent %zu, funding through the\n"
            "last 30 days, so the two can cover different windows. The Funding column\n"
            "below is the venue's own figure since each position opened and will not\n"
            "tie out against the funding line here.",
            format_usd_fine(realized.pnl + realized.fees, closed, sizeof(closed)), realized.fills,
            format_usd_fine(-realized.fees, fees, sizeof(fees)),
            format_usd_fine(funding, paid, sizeof(paid)), buf, UiEventStore::kMaxFills);
    }
    ImGui::SameLine(0.0F, kGap);
    stat("of it funding", slot, signed_color(funding), format_usd_fine(funding, buf, sizeof(buf)));
    ImGui::SameLine(0.0F, kGap);
    stat("Margin used", slot, kColorTextPrimary, format_usd(margin, buf, sizeof(buf)));
    ImGui::SameLine(0.0F, kGap);
    stat("Cost basis", slot, kColorTextPrimary, format_usd(cost, buf, sizeof(buf)));
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip(
            "USDC posted to open the open positions: entry notional over leverage,\n"
            "summed. Unlike margin used it does not move with the mark.");

    if (ctx.portfolio.position_count == 0)
        return;
    ImGui::SameLine(0.0F, kGap);
    if (ImGui::Button("Close All"))
        ImGui::OpenPopup("confirm_close_all");
    if (ImGui::BeginPopupModal("confirm_close_all", nullptr, ImGuiWindowFlags_AlwaysAutoResize)) {
        ImGui::Text("Close all %u positions at market?", ctx.portfolio.position_count);
        ImGui::TextDisabled("Each is sent as a reduce-only IOC at up to %.1f%% slippage.",
                            static_cast<double>(exec::Rounder::kDefaultSlippageBps) / 100.0);
        ImGui::Separator();
        if (ImGui::Button("Close all")) {
            for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
                const portfolio::Position& row = ctx.portfolio.positions[i];
                submit_close(ctx, row, resolve_row(ctx, row));
            }
            ImGui::CloseCurrentPopup();
        }
        ImGui::SameLine();
        if (ImGui::Button("Cancel"))
            ImGui::CloseCurrentPopup();
        ImGui::EndPopup();
    }
}

void draw_row(PanelContext& ctx, const portfolio::Position& row) {
    const pc_position& p = row.value;
    const RowView view = resolve_row(ctx, row);
    char buf[48];

    ImGui::TableNextColumn();
    ImGui::TextUnformatted(view.coin);
    ImGui::SameLine();
    ImGui::TextDisabled("%ux %s", p.leverage, p.is_cross ? "cross" : "isolated");

    ImGui::TableNextColumn();
    ImGui::TextColored(signed_color(p.szi), "%s %s",
                       format_qty(p.szi, view.sz_decimals, buf, sizeof(buf)), view.coin);
    cell(format_usd(p.position_value, buf, sizeof(buf)));
    cell(format_px(p.entry_px, view.sz_decimals, buf, sizeof(buf)));
    cell(view.mark > 0 ? format_px(view.mark, view.sz_decimals, buf, sizeof(buf)) : nullptr,
         view.mark_is_live ? nullptr : &kColorTextMuted);
    if (view.mark > 0 && !view.mark_is_live && ImGui::IsItemHovered())
        ImGui::SetTooltip(
            "From the venue's position value: only the selected instrument has a\n"
            "live mark feed.");

    ImGui::TableNextColumn();
    char roe[32];
    // Basis points to a kScale-scaled fraction.
    format_pct(static_cast<int64_t>(view.roe_bps) * (kScale / 10'000), 2, roe, sizeof(roe));
    ImGui::TextColored(signed_color(view.unrealized), "%s (%s)",
                       format_usd(view.unrealized, buf, sizeof(buf)), roe);

    const portfolio::PositionRealized realized = event_store().position_realized(row.asset, p.szi);
    cell(realized.fills > 0 ? format_usd_fine(realized.pnl, buf, sizeof(buf)) : nullptr,
         &signed_color(realized.pnl));
    if (realized.fills > 0 && ImGui::IsItemHovered()) {
        char fees[32];
        ImGui::SetTooltip(
            "Closed P&L net of fees since this position opened (from flat, or by flipping\n"
            "side): %s in fees over %u fills. Until any size is closed this is just the\n"
            "fees paid to open it. Trading only; funding is the column to the right.%s",
            format_usd_fine(realized.fees, fees, sizeof(fees)), realized.fills,
            realized.complete
                ? ""
                : "\n\nPartial: the fill that opened this position is older than the fill\n"
                  "history held here, so earlier closes are missing.");
    }

    ImGui::TableNextColumn();
    if (view.liq_px > 0) {
        ImGui::TextColored(kColorWarning, "%s",
                           format_px(view.liq_px, view.sz_decimals, buf, sizeof(buf)));
        if (view.liq_is_estimate) {
            ImGui::SameLine();
            ImGui::TextDisabled("est");
        }
    } else {
        ImGui::TextDisabled("--");
        if (ImGui::IsItemHovered())
            ImGui::SetTooltip(
                "The venue has not published a liquidation price for this position,\n"
                "and there is not enough account state yet to estimate one.");
    }
    cell(format_usd(p.margin_used, buf, sizeof(buf)));
    cell(format_usd(portfolio::position_cost_basis(p), buf, sizeof(buf)));
    // The venue counts funding PAID, so a credit arrives negative. Flipped, so that positive
    // means money earned in every column of this panel.
    cell(format_usd_fine(-p.cum_funding, buf, sizeof(buf)), &signed_color(-p.cum_funding));

    ImGui::TableNextColumn();
    if (ImGui::SmallButton("Close"))
        ImGui::OpenPopup("confirm_close");
    ImGui::SameLine();
    if (ImGui::SmallButton("TP/SL")) {
        // Fields typed for one coin are never carried over to another.
        if (g_state.tpsl_asset != row.asset)
            g_state.tp = g_state.sl = LegFields{};
        g_state.tpsl_asset = row.asset;
        ImGui::OpenPopup("position_tpsl");
    }
    if (ImGui::BeginPopupModal("confirm_close", nullptr, ImGuiWindowFlags_AlwaysAutoResize)) {
        char qty[32], mark[32];
        ImGui::Text("Close %s %s (%s) at market?",
                    format_qty(view.abs_size, view.sz_decimals, qty, sizeof(qty)), view.coin,
                    p.szi > 0 ? "long" : "short");
        ImGui::TextDisabled("Mark %s -- reduce-only IOC at up to %.1f%% slippage.",
                            format_px(view.mark, view.sz_decimals, mark, sizeof(mark)),
                            static_cast<double>(exec::Rounder::kDefaultSlippageBps) / 100.0);
        ImGui::TextColored(signed_color(view.unrealized), "Realizes %s before fees",
                           format_usd(view.unrealized, buf, sizeof(buf)));
        ImGui::Separator();
        if (ImGui::Button("Close position")) {
            submit_close(ctx, row, view);
            ImGui::CloseCurrentPopup();
        }
        ImGui::SameLine();
        if (ImGui::Button("Cancel"))
            ImGui::CloseCurrentPopup();
        ImGui::EndPopup();
    }
    if (ImGui::BeginPopupModal("position_tpsl", nullptr, ImGuiWindowFlags_AlwaysAutoResize)) {
        draw_tpsl_dialog(ctx, row, view);
        ImGui::EndPopup();
    }
}

}  // namespace

void draw_positions(PanelContext& ctx) {
    if (!ImGui::Begin(kWindowPositions)) {
        ImGui::End();
        return;
    }
    draw_summary(ctx);
    ImGui::Separator();
    if (ctx.portfolio.position_count == 0) {
        ImGui::TextDisabled("No open positions.");
    } else if (ImGui::BeginTable("positions", static_cast<int>(std::size(kColumns)),
                                 ImGuiTableFlags_Borders | ImGuiTableFlags_RowBg |
                                     ImGuiTableFlags_Resizable | ImGuiTableFlags_ScrollX)) {
        const ImGuiStyle& style = ImGui::GetStyle();
        const float buttons = text_width("Close") + text_width("TP/SL") +
                              style.FramePadding.x * 4.0F + style.ItemSpacing.x + 2.0F;
        for (const Column& column : kColumns)
            ImGui::TableSetupColumn(column.name, ImGuiTableColumnFlags_WidthFixed,
                                    column.widest != nullptr ? text_width(column.widest) : buttons);
        ImGui::TableNextRow(ImGuiTableRowFlags_Headers);
        for (int i = 0; i < static_cast<int>(std::size(kColumns)); ++i) {
            if (!ImGui::TableSetColumnIndex(i))
                continue;
            ImGui::PushID(i);
            ImGui::TableHeader(kColumns[i].name);
            if (kColumns[i].tooltip != nullptr && ImGui::IsItemHovered())
                ImGui::SetTooltip("%s", kColumns[i].tooltip);
            ImGui::PopID();
        }
        for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
            // Keyed by asset, not row index: the snapshot is rebuilt every few seconds, and a
            // shifted index would re-point an open dialog at another coin.
            ImGui::PushID(static_cast<int>(ctx.portfolio.positions[i].asset));
            ImGui::TableNextRow();
            draw_row(ctx, ctx.portfolio.positions[i]);
            ImGui::PopID();
        }
        ImGui::EndTable();
    }

    constexpr uint64_t kNoteMs = 6'000;
    if (g_state.note[0] != '\0' && ctx.now_ms - g_state.note_ms <= kNoteMs)
        ImGui::TextColored(g_state.note_error ? kColorAsk : kColorBid, "%s", g_state.note);
    ImGui::End();
}

}  // namespace pc::ui
