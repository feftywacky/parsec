#include <imgui.h>

#include <algorithm>
#include <cstdio>
#include <cstring>

#include "exec/rounder.hpp"
#include "exec/slippage.hpp"
#include "portfolio/collateral.hpp"
#include "portfolio/order_preview.hpp"
#include "ui/app_window.hpp"
#include "ui/panels.hpp"
#include "ui/position_levels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

// How a TP/SL field is read: a trigger price, or a percentage move of the POSITION, leverage
// included -- "10%" at 10x is a 1% move in the coin.
enum class TpSlUnit : uint8_t { Price, Pct };

const char* tpsl_unit_label(TpSlUnit unit) noexcept {
    return unit == TpSlUnit::Pct ? "%" : "price";
}

// The ticket's own input state: text buffers, the TP/SL fields and the note under the button.
struct TicketPrefs {
    char px_buf[32]{};
    char sz_buf[32]{};
    // The size field's unit: coins, or USDC converted at the order's price. ViewState::ticket_sz is
    // always coins.
    bool size_in_usd{false};
    // What the trader fixed last (coins, USDC or a share of the maximum); ticket_sz is worked out
    // from it every frame.
    portfolio::SizeIntent size{};
    bool sz_field_active{false};
    float pct_slider{0.0F};
    bool tpsl_enabled{false};
    // TP/SL legs rest as limit orders at their trigger instead of firing at market: no slippage,
    // but a gap can leave one unfilled.
    bool tpsl_limit{false};
    char tp_buf[32]{};
    char sl_buf[32]{};
    TpSlUnit tp_unit{TpSlUnit::Price};
    TpSlUnit sl_unit{TpSlUnit::Price};
    bool synced_from_view{false};  // one-shot: seed px_buf/sz_buf from ViewState on first draw
    // What the last submit or rejection said, shown under the button for a few seconds: the Status
    // tab is not where a trader is looking when they press Buy.
    char submit_note[128]{};
    uint64_t submit_note_ms{};
    bool submit_note_error{};
    // Toasts already mirrored into `submit_note`. A count, so a repeated rejection announces itself
    // again.
    uint64_t seen_toasts{};
    uint32_t settings_asset{PC_ASSET_NONE};
    bool settings_touched{false};
};
TicketPrefs g_prefs;

// One take-profit or stop-loss leg as typed. The same struct feeds the preview line and the child
// order, so what is displayed is what gets signed.
struct TpSlLeg {
    bool present{};        // the field is non-empty: the trader is asking for this leg
    bool valid{};          // parsed cleanly AND lands on the correct side of the entry price
    Px trigger{};          // absolute trigger, already rounded to the asset's tick
    int64_t px_pct_1e8{};  // signed move of the coin's PRICE from entry, kScale-scaled
    int64_t pct_1e8{};     // the same move as the POSITION sees it: px_pct_1e8 * leverage.
    Usd pnl{};             // realised PnL if this leg fills at its trigger; signed
    const char* error{};   // why `valid` is false, for the blocked line
};

// Reads a leg's field against the order's entry price: the limit price, or the touch for a market
// order. A percentage is a magnitude whose direction follows from the leg and the side.
TpSlLeg resolve_tpsl_leg(const char* text, TpSlUnit unit, bool is_tp, bool is_buy, Px entry, Qty sz,
                         uint32_t leverage, exec::AssetPrecision precision) noexcept {
    TpSlLeg leg{};
    if (!text || !*text)
        return leg;
    leg.present = true;
    if (entry <= 0) {
        leg.error = "no entry price yet";
        return leg;
    }
    // A long takes profit above entry and stops out below; a short is the mirror.
    const bool above_entry = (is_buy == is_tp);

    const uint32_t lev = leverage > 0 ? leverage : 1;

    Px raw = 0;
    if (unit == TpSlUnit::Pct) {
        Px pct{};
        if (!parse_fixed(text, &pct) || pct <= 0) {
            leg.error = "percent must be a positive number";
            return leg;
        }
        // The position moves `leverage` times as far as the coin does.
        const __int128 denominator = static_cast<__int128>(100) * kScale * lev;
        const __int128 delta = static_cast<__int128>(entry) * pct / denominator;
        raw = above_entry ? entry + static_cast<Px>(delta) : entry - static_cast<Px>(delta);
        if (raw <= 0) {
            leg.error = "percent is larger than the whole position";
            return leg;
        }
    } else {
        if (!parse_fixed(text, &raw) || raw <= 0) {
            leg.error = "trigger must be a positive price";
            return leg;
        }
    }

    // The child order's side decides which tick the trigger rounds to.
    const Side child_side = is_buy ? Side::Sell : Side::Buy;
    leg.trigger = exec::Rounder::round_px(raw, child_side, precision);
    if (leg.trigger <= 0) {
        leg.error = "trigger rounds to zero at this tick size";
        return leg;
    }
    // Checked after rounding, which can push a trigger a tick onto the wrong side of entry; the
    // venue then rejects the whole group.
    if (above_entry && leg.trigger <= entry) {
        leg.error = is_tp ? "take profit must be above the entry price"
                          : "stop loss must be above the entry price";
        return leg;
    }
    if (!above_entry && leg.trigger >= entry) {
        leg.error = is_tp ? "take profit must be below the entry price"
                          : "stop loss must be below the entry price";
        return leg;
    }

    leg.px_pct_1e8 =
        static_cast<int64_t>((static_cast<__int128>(leg.trigger - entry) * kScale) / entry);
    // Signed by what the move does to the position: a short's take-profit is a fall in price.
    leg.pct_1e8 = portfolio::roe_from_price_move(leg.px_pct_1e8, lev);
    if (!is_buy)
        leg.pct_1e8 = -leg.pct_1e8;
    leg.pnl = is_buy ? notional(leg.trigger - entry, sz) : notional(entry - leg.trigger, sz);
    leg.valid = true;
    return leg;
}

// A plain "1234.56" that parse_fixed() can read back, for a size typed in USDC.
void format_usd_plain(Usd value, char* out, size_t cap) noexcept {
    if (value < 0)
        value = 0;
    const int64_t whole = value / kScale;
    const int64_t cents = (value % kScale) / (kScale / 100);
    std::snprintf(out, cap, "%lld.%02lld", static_cast<long long>(whole),
                  static_cast<long long>(cents));
}

Px blended_entry(Px old_entry, Qty old_size, Px new_entry, Qty new_size) noexcept {
    const __int128 old_abs = old_size < 0 ? -static_cast<__int128>(old_size) : old_size;
    const __int128 new_abs = new_size < 0 ? -static_cast<__int128>(new_size) : new_size;
    const __int128 total = old_abs + new_abs;
    if (total <= 0)
        return new_entry;
    return static_cast<Px>(
        (static_cast<__int128>(old_entry) * old_abs + static_cast<__int128>(new_entry) * new_abs) /
        total);
}

ImVec4 shade(ImVec4 c, float k) noexcept {
    // k > 0 lightens toward white, k < 0 darkens toward black; alpha untouched.
    auto ch = [k](float v) {
        return k >= 0 ? v + (1.0F - v) * k : v * (1.0F + k);
    };
    return ImVec4(ch(c.x), ch(c.y), ch(c.z), c.w);
}

// Every button on the ticket: a lighter fill and an outline on hover, a darker fill while held.
bool ticket_button(const char* label, ImVec2 size, ImVec4 fill, ImVec4 text) {
    ImGui::PushStyleVar(ImGuiStyleVar_FrameRounding, 4.0F);
    ImGui::PushStyleColor(ImGuiCol_Button, fill);
    ImGui::PushStyleColor(ImGuiCol_ButtonHovered, shade(fill, 0.14F));
    ImGui::PushStyleColor(ImGuiCol_ButtonActive, shade(fill, -0.18F));
    ImGui::PushStyleColor(ImGuiCol_Text, text);
    const bool clicked = ImGui::Button(label, size);
    ImGui::PopStyleColor(4);
    ImGui::PopStyleVar();
    // IsItemHovered is false for disabled items by default, so disabled buttons stay inert.
    if (ImGui::IsItemHovered()) {
        ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        ImVec4 edge = shade(fill, 0.35F);
        edge.w = 0.9F;
        ImGui::GetWindowDrawList()->AddRect(ImGui::GetItemRectMin(), ImGui::GetItemRectMax(),
                                            ImGui::GetColorU32(edge), 4.0F, 0, 1.0F);
    }
    return clicked;
}

}  // namespace

void draw_ticket(PanelContext& ctx) {
    if (!ImGui::Begin(kWindowTicket)) {
        ImGui::End();
        return;
    }

    // A price clicked in the book fills the limit price, once, and switches to Limit.
    if (ctx.view.price_pick_pending) {
        ctx.view.ticket_px = ctx.view.picked_px;
        ctx.view.ticket_market = false;
        format_px(ctx.view.picked_px, ctx.sz_decimals, g_prefs.px_buf, sizeof(g_prefs.px_buf));
        ctx.view.price_pick_pending = false;
    }

    if (!ctx.instrument.valid()) {
        ImGui::TextDisabled("No instrument selected.");
        ImGui::End();
        return;
    }

    if (!g_prefs.synced_from_view) {
        format_px(ctx.view.ticket_px, ctx.sz_decimals, g_prefs.px_buf, sizeof(g_prefs.px_buf));
        format_qty(ctx.view.ticket_sz, ctx.sz_decimals, g_prefs.sz_buf, sizeof(g_prefs.sz_buf));
        g_prefs.synced_from_view = true;
    }

    const app::AssetOption* asset_option = nullptr;
    for (uint32_t i = 0; i < ctx.universe.count; ++i) {
        if (ctx.universe.assets[i].asset == ctx.instrument.asset) {
            asset_option = &ctx.universe.assets[i];
            break;
        }
    }
    const uint32_t max_leverage =
        asset_option && asset_option->max_leverage > 0 ? asset_option->max_leverage : 50;
    const bool only_isolated = asset_option && asset_option->only_isolated;
    const portfolio::Position* current_position =
        find_position(ctx.portfolio, ctx.instrument.asset);

    // Leverage and margin mode start from what the venue holds for this asset. Once the user
    // touches either, their choice stands until the asset changes.
    if (g_prefs.settings_asset != ctx.instrument.asset) {
        g_prefs.settings_asset = ctx.instrument.asset;
        g_prefs.settings_touched = false;
    }
    if (!g_prefs.settings_touched && ctx.portfolio.asset_data_valid &&
        ctx.portfolio.asset_data_asset == ctx.instrument.asset) {
        if (ctx.portfolio.asset_data.leverage > 0)
            ctx.view.ticket_leverage = std::min(ctx.portfolio.asset_data.leverage, max_leverage);
        ctx.view.ticket_cross = ctx.portfolio.asset_data.is_cross != 0 && !only_isolated;
    }
    if (only_isolated)
        ctx.view.ticket_cross = false;

    // Widths are derived from the panel, so every row ends at the same x at any docked width.
    const ImGuiStyle& style = ImGui::GetStyle();
    const float panel_w = ImGui::GetContentRegionAvail().x;
    const float gap = style.ItemSpacing.x;
    auto text_w = [](const char* text) {
        return ImGui::CalcTextSize(text).x;
    };
    auto button_w = [&](const char* text) {
        return text_w(text) + style.FramePadding.x * 2.0F;
    };
    // A combo is text plus the arrow button, which ImGui draws at frame height.
    const float unit_combo_w =
        text_w("USDC") + ImGui::GetFrameHeight() + style.FramePadding.x * 2.0F;
    // One field width for price, size and both TP/SL legs, set by the widest trailing label.
    const float trailing_w =
        std::max({button_w("Mid") + gap + text_w("Price"), unit_combo_w + gap + text_w("Size"),
                  unit_combo_w + gap + text_w("Take profit")});
    const float field_w = std::max(72.0F, panel_w - trailing_w - gap);
    auto slider_w = [&](const char* label) {
        return std::max(72.0F, panel_w - text_w(label) - gap);
    };

    // Leverage and margin mode are one setting at the venue and travel together.
    auto push_margin_setting = [&]() {
        if (!ctx.portfolio.account_valid)
            return;
        app::UiCommand command{};
        command.kind = app::UiCommandKind::SetLeverage;
        command.asset = ctx.instrument.asset;
        command.leverage = ctx.view.ticket_leverage;
        command.is_cross = ctx.view.ticket_cross;
        send_command(ctx, command);
    };

    // Segmented buttons for the mode and side rows. The idle fill is explicit so that hover cannot
    // fall back to ImGui's default.
    const ImVec4 kSegmentIdle = kColorBgRaised;
    // Neutral: green and red on this panel mean long and short, nothing else.
    const ImVec4 kSegmentOn{0.235F, 0.247F, 0.271F, 1.0F};  // #3C3F45
    const float segment_w = std::max(64.0F, (panel_w - gap) * 0.5F);
    auto segment = [&](const char* label, bool active, ImVec4 on_fill, ImVec4 on_text) {
        return ticket_button(label, ImVec2(segment_w, 0), active ? on_fill : kSegmentIdle,
                             active ? on_text : kColorTextMuted);
    };

    // Margin mode first: it is sent to the venue on click, and the rest of the ticket is priced
    // under it.
    ImGui::BeginDisabled(only_isolated);
    if (segment("Cross", ctx.view.ticket_cross, kSegmentOn, kColorTextPrimary) &&
        !ctx.view.ticket_cross) {
        ctx.view.ticket_cross = true;
        g_prefs.settings_touched = true;
        push_margin_setting();
    }
    ImGui::SameLine();
    if (segment("Isolated", !ctx.view.ticket_cross, kSegmentOn, kColorTextPrimary) &&
        ctx.view.ticket_cross) {
        ctx.view.ticket_cross = false;
        g_prefs.settings_touched = true;
        push_margin_setting();
    }
    ImGui::EndDisabled();

    if (segment("Limit", !ctx.view.ticket_market, kSegmentOn, kColorTextPrimary))
        ctx.view.ticket_market = false;
    ImGui::SameLine();
    if (segment("Market", ctx.view.ticket_market, kSegmentOn, kColorTextPrimary))
        ctx.view.ticket_market = true;

    if (segment("Buy / Long", ctx.view.ticket_is_buy, kColorBid, kColorBg))
        ctx.view.ticket_is_buy = true;
    ImGui::SameLine();
    if (segment("Sell / Short", !ctx.view.ticket_is_buy, kColorAsk, kColorBg))
        ctx.view.ticket_is_buy = false;

    const Side side = ctx.view.ticket_is_buy ? Side::Buy : Side::Sell;

    // What one coin is worth for the % slider and the availability lines: the venue's own mark from
    // activeAssetData, else the context mark, else the mid.
    const bool sizing_data_ready = ctx.portfolio.account_valid && ctx.portfolio.asset_data_valid &&
                                   ctx.portfolio.asset_data_asset == ctx.instrument.asset;
    Px sizing_ref = sizing_data_ready ? ctx.portfolio.asset_data.mark : 0;
    if (sizing_ref <= 0)
        sizing_ref = ctx.instrument.ctx.mark_px();
    if (sizing_ref <= 0)
        sizing_ref = ctx.instrument.bbo.execution_mid();

    const char* coin_name = asset_option && asset_option->name[0] ? asset_option->name : "coin";

    // The price THIS order trades at. The size field's USDC mode converts at it, so the field
    // agrees with the Order value row below.
    const Px entry_touch = ctx.view.ticket_is_buy ? ctx.instrument.bbo.execution_ask_px()
                                                  : ctx.instrument.bbo.execution_bid_px();
    Px entry_ref = ctx.view.ticket_market ? entry_touch : ctx.view.ticket_px;
    if (entry_ref <= 0)
        entry_ref = sizing_ref;

    // Rewrites the size text from ViewState::ticket_sz in the selected unit.
    auto refresh_size_buf = [&]() {
        if (g_prefs.size_in_usd)
            format_usd_plain(entry_ref > 0 ? notional(entry_ref, ctx.view.ticket_sz) : 0,
                             g_prefs.sz_buf, sizeof(g_prefs.sz_buf));
        else
            format_qty(ctx.view.ticket_sz, ctx.sz_decimals, g_prefs.sz_buf, sizeof(g_prefs.sz_buf));
    };

    // In Market mode the price field is read-only and shows the touch the order would cross.
    if (ctx.view.ticket_market) {
        const Px live_touch = ctx.view.ticket_is_buy ? ctx.instrument.bbo.execution_ask_px()
                                                     : ctx.instrument.bbo.execution_bid_px();
        if (live_touch > 0) {
            ctx.view.ticket_px = live_touch;
            format_px(live_touch, ctx.sz_decimals, g_prefs.px_buf, sizeof(g_prefs.px_buf));
        }
    }
    const Px live_mid = ctx.instrument.bbo.execution_mid();
    ImGui::BeginDisabled(ctx.view.ticket_market);
    ImGui::SetNextItemWidth(field_w);
    if (ImGui::InputText("##ticket_px", g_prefs.px_buf, sizeof(g_prefs.px_buf))) {
        Px parsed{};
        if (parse_fixed(g_prefs.px_buf, &parsed))
            ctx.view.ticket_px = parsed;
    }
    const bool px_field_active = ImGui::IsItemActive();
    ImGui::SameLine();
    ImGui::BeginDisabled(live_mid <= 0);
    if (ticket_button("Mid", ImVec2(0, 0), kSegmentIdle, kColorTextPrimary)) {
        ctx.view.ticket_px = live_mid;
        format_px(live_mid, ctx.sz_decimals, g_prefs.px_buf, sizeof(g_prefs.px_buf));
    }
    ImGui::EndDisabled();
    ImGui::EndDisabled();
    ImGui::SameLine();
    ImGui::TextUnformatted("Price");

    // Read again now the price field has been drawn, so a USDC size follows this frame's keystroke.
    entry_ref = ctx.view.ticket_market ? entry_touch : ctx.view.ticket_px;
    if (entry_ref <= 0)
        entry_ref = sizing_ref;

    // The most this side can trade. The venue's maxTradeSzs already accounts for free margin,
    // leverage, the open position and the margin mode, and is the only ceiling. Until the first
    // activeAssetData arrives it is estimated: free collateral is margin, so it is multiplied by
    // leverage to become a notional.
    const Qty max_qty = sizing_data_ready
                            ? (ctx.view.ticket_is_buy ? ctx.portfolio.asset_data.max_trade_buy
                                                      : ctx.portfolio.asset_data.max_trade_sell)
                            : 0;
    Qty pct_ceiling = max_qty;
    if (!sizing_data_ready && ctx.portfolio.account_valid && sizing_ref > 0) {
        const __int128 budget =
            static_cast<__int128>(portfolio::free_collateral(
                ctx.portfolio.account, ctx.portfolio.spot, ctx.portfolio.spot_valid)) *
            ctx.view.ticket_leverage;
        const __int128 sz128 = budget * kScale / sizing_ref;
        pct_ceiling = sz128 > 0 ? static_cast<Qty>(sz128) : 0;
    }

    // The size is whatever the trader fixed last, worked out again every frame: a share of the
    // maximum follows leverage, margin mode and side; a USDC amount follows the price. Without
    // this a 50% drag at 40x stayed the same number of coins at 5x.
    g_prefs.size.coins = ctx.view.ticket_sz;
    ctx.view.ticket_sz = portfolio::resolve_size(g_prefs.size, entry_ref, pct_ceiling);
    g_prefs.size.coins = ctx.view.ticket_sz;
    // The text follows too, except the figure the trader typed themselves.
    const bool typed_text =
        g_prefs.size.by == portfolio::SizeBy::Pct
            ? false
            : (g_prefs.size.by == portfolio::SizeBy::Usd) == g_prefs.size_in_usd;
    if (!typed_text && !g_prefs.sz_field_active)
        refresh_size_buf();

    ImGui::SetNextItemWidth(field_w);
    if (ImGui::InputText("##ticket_sz", g_prefs.sz_buf, sizeof(g_prefs.sz_buf))) {
        Px parsed{};
        if (parse_fixed(g_prefs.sz_buf, &parsed)) {
            if (g_prefs.size_in_usd) {
                g_prefs.size.by = portfolio::SizeBy::Usd;
                g_prefs.size.usd = parsed;
            } else {
                g_prefs.size.by = portfolio::SizeBy::Coins;
                g_prefs.size.coins = parsed;
            }
            ctx.view.ticket_sz = portfolio::resolve_size(g_prefs.size, entry_ref, pct_ceiling);
        }
    }
    const bool sz_field_active = ImGui::IsItemActive();
    g_prefs.sz_field_active = sz_field_active;
    ImGui::SameLine();
    ImGui::SetNextItemWidth(unit_combo_w);
    if (ImGui::BeginCombo("##ticket_sz_unit", g_prefs.size_in_usd ? "USDC" : coin_name)) {
        if (ImGui::Selectable(coin_name, !g_prefs.size_in_usd) && g_prefs.size_in_usd) {
            g_prefs.size_in_usd = false;
            if (g_prefs.size.by == portfolio::SizeBy::Usd)
                g_prefs.size.by = portfolio::SizeBy::Coins;
            refresh_size_buf();
        }
        if (ImGui::Selectable("USDC", g_prefs.size_in_usd) && !g_prefs.size_in_usd) {
            g_prefs.size_in_usd = true;
            if (g_prefs.size.by == portfolio::SizeBy::Coins) {
                g_prefs.size.by = portfolio::SizeBy::Usd;
                g_prefs.size.usd = notional(entry_ref, ctx.view.ticket_sz);
            }
            refresh_size_buf();
        }
        ImGui::EndCombo();
    }
    ImGui::SameLine();
    ImGui::TextUnformatted("Size");
    // A size that was typed puts the slider where that size really is.
    if (g_prefs.size.by != portfolio::SizeBy::Pct && pct_ceiling > 0)
        g_prefs.pct_slider =
            static_cast<float>(portfolio::pct_of_max(ctx.view.ticket_sz, pct_ceiling));
    ImGui::SetNextItemWidth(slider_w("% of max"));
    if (ImGui::SliderFloat("##ticket_pct", &g_prefs.pct_slider, 0.0F, 100.0F, "%.0f%%")) {
        g_prefs.size.by = portfolio::SizeBy::Pct;
        g_prefs.size.pct = static_cast<int>(g_prefs.pct_slider);
        ctx.view.ticket_sz = portfolio::resolve_size(g_prefs.size, entry_ref, pct_ceiling);
        refresh_size_buf();
    }
    ImGui::SameLine();
    ImGui::TextUnformatted("% of max");

    const exec::AssetPrecision precision{ctx.sz_decimals};
    // A market order is shown and valued at the touch it crosses, not at the mid nor at the
    // slippage-padded limit that is signed.
    const Px touch_px = side == Side::Buy ? ctx.instrument.bbo.execution_ask_px()
                                          : ctx.instrument.bbo.execution_bid_px();
    const Px reference = touch_px > 0 ? touch_px : ctx.instrument.bbo.execution_mid();

    Px final_px = 0;
    // The limit that is signed: padded for a market order, `final_px` for a limit.
    Px signed_px = 0;
    bool have_price = true;
    if (ctx.view.ticket_market) {
        if (reference > 0) {
            final_px =
                exec::Rounder::round_px(reference, side, precision, exec::RoundMode::Passive);
            signed_px = exec::Rounder::marketable_px(reference, side,
                                                     exec::Rounder::kDefaultSlippageBps, precision);
        } else {
            have_price = false;
        }
    } else {
        final_px =
            exec::Rounder::round_px(ctx.view.ticket_px, side, precision, exec::RoundMode::Passive);
        signed_px = final_px;
        have_price = final_px > 0;
    }

    ImGui::Checkbox("Reduce only", &ctx.view.ticket_reduce_only);
    ImGui::SameLine();
    ImGui::Checkbox("TP/SL", &g_prefs.tpsl_enabled);
    if (g_prefs.tpsl_enabled) {
        ImGui::SameLine();
        ImGui::Checkbox("Limit TP/SL", &g_prefs.tpsl_limit);
        if (ImGui::IsItemHovered())
            ImGui::SetTooltip(
                "Checked: each leg rests a limit order at its trigger price once\n"
                "triggered (no slippage, may not fill on a gap).\n"
                "Unchecked: each leg fires a market order.");
    }

    // Legs attach to limit and market orders alike; a percentage is measured from `final_px`.
    TpSlLeg tp_leg{};
    TpSlLeg sl_leg{};
    if (g_prefs.tpsl_enabled) {
        const Qty preview_sz = exec::Rounder::round_sz(ctx.view.ticket_sz, precision);
        // Changing a field's unit rewrites its text to the same value in the new unit, so "2" is
        // never silently reread as a $2 trigger or as 2%.
        auto unit_combo = [&](const char* id, TpSlUnit* unit, char* buf, size_t cap,
                              const TpSlLeg& leg) {
            ImGui::SetNextItemWidth(unit_combo_w);
            if (!ImGui::BeginCombo(id, tpsl_unit_label(*unit)))
                return;
            auto option = [&](TpSlUnit candidate) {
                if (!ImGui::Selectable(tpsl_unit_label(candidate), *unit == candidate) ||
                    *unit == candidate)
                    return;
                *unit = candidate;
                if (!leg.valid)
                    return;
                if (candidate == TpSlUnit::Price) {
                    format_px(leg.trigger, ctx.sz_decimals, buf, cap);
                    return;
                }
                // Magnitude only: the sign is implied by the leg and the side.
                const int64_t mag = leg.pct_1e8 < 0 ? -leg.pct_1e8 : leg.pct_1e8;
                std::snprintf(buf, cap, "%lld.%02lld", static_cast<long long>(mag * 100 / kScale),
                              static_cast<long long>((mag * 100 % kScale) * 100 / kScale));
            };
            option(TpSlUnit::Price);
            option(TpSlUnit::Pct);
            ImGui::EndCombo();
        };

        auto leg_row = [&](const char* field_id, const char* combo_id, const char* label, char* buf,
                           size_t cap, TpSlUnit* unit, bool is_tp) -> TpSlLeg {
            ImGui::SetNextItemWidth(field_w);
            ImGui::InputText(field_id, buf, cap);
            // Resolved after the input, so the preview reflects this frame's keystroke.
            const TpSlLeg leg =
                resolve_tpsl_leg(buf, *unit, is_tp, ctx.view.ticket_is_buy, final_px, preview_sz,
                                 ctx.view.ticket_leverage, precision);
            ImGui::SameLine();
            unit_combo(combo_id, unit, buf, cap, leg);
            ImGui::SameLine();
            ImGui::TextUnformatted(label);
            // Shows the unit that was NOT typed, the coin's own move when leverage makes it differ,
            // and the P&L the leg is for.
            if (leg.valid) {
                char px_disp[32], pct_disp[32], px_pct_disp[32], pnl_disp[32];
                format_px(leg.trigger, ctx.sz_decimals, px_disp, sizeof(px_disp));
                format_pct(leg.pct_1e8, 2, pct_disp, sizeof(pct_disp));
                format_pct(leg.px_pct_1e8, 2, px_pct_disp, sizeof(px_pct_disp));
                format_usd(leg.pnl < 0 ? -leg.pnl : leg.pnl, pnl_disp, sizeof(pnl_disp));
                const ImVec4 color = leg.pnl >= 0 ? kColorBid : kColorAsk;
                const char* verb = leg.pnl >= 0 ? "gain" : "loss";
                if (ctx.view.ticket_leverage > 1) {
                    ImGui::TextColored(color, "= %s (%s at %ux -- %s move) -- %s %s", px_disp,
                                       pct_disp, ctx.view.ticket_leverage, px_pct_disp, verb,
                                       pnl_disp);
                } else {
                    ImGui::TextColored(color, "= %s (%s) -- %s %s", px_disp, pct_disp, verb,
                                       pnl_disp);
                }
            } else if (leg.present && leg.error) {
                ImGui::TextColored(kColorAsk, "%s", leg.error);
            } else {
                // The line is always there, so typing into the field above does not push the
                // rest of the ticket down.
                ImGui::TextDisabled("%s", is_tp ? "Leave empty for no take profit."
                                                : "Leave empty for no stop loss.");
            }
            return leg;
        };

        tp_leg = leg_row("##ticket_tp", "##ticket_tp_unit", "Take profit", g_prefs.tp_buf,
                         sizeof(g_prefs.tp_buf), &g_prefs.tp_unit, true);
        sl_leg = leg_row("##ticket_sl", "##ticket_sl_unit", "Stop loss", g_prefs.sl_buf,
                         sizeof(g_prefs.sl_buf), &g_prefs.sl_unit, false);
    }
    // A leg that was typed but cannot be sent stops the submit: the venue rejects a TP/SL group as
    // a whole, parent included.
    const bool tpsl_blocked =
        (tp_leg.present && !tp_leg.valid) || (sl_leg.present && !sl_leg.valid);

    ctx.view.ticket_leverage =
        std::clamp(ctx.view.ticket_leverage, uint32_t{1}, std::max(max_leverage, uint32_t{1}));
    int leverage_i = static_cast<int>(ctx.view.ticket_leverage);
    ImGui::SetNextItemWidth(slider_w("Leverage"));
    if (ImGui::SliderInt("##ticket_leverage", &leverage_i, 1, static_cast<int>(max_leverage),
                         "%dx")) {
        ctx.view.ticket_leverage = static_cast<uint32_t>(leverage_i);
        g_prefs.settings_touched = true;
    }
    // Sent once when the drag ends: every send is a signed action against the rate budget.
    if (ImGui::IsItemDeactivatedAfterEdit())
        push_margin_setting();
    ImGui::SameLine();
    ImGui::TextUnformatted("Leverage");

    // The submit button and the line under it are given their place here and drawn at the very
    // end, once everything they depend on is known. Whatever grows or shrinks below them (a
    // warning, an extra row) then cannot move the button out from under the pointer.
    ImGui::Spacing();
    const float submit_h = ImGui::GetFrameHeight() + 6.0F;
    const ImVec2 submit_pos = ImGui::GetCursorScreenPos();
    ImGui::Dummy(ImVec2(panel_w, submit_h));
    const float status_h = ImGui::GetTextLineHeightWithSpacing() * 2.0F;
    const ImVec2 status_pos = ImGui::GetCursorScreenPos();
    ImGui::Dummy(ImVec2(panel_w, status_h));
    ImGui::Separator();

    const Qty final_sz = exec::Rounder::round_sz(ctx.view.ticket_sz, precision);

    const Usd order_value = have_price ? notional(final_px, final_sz) : 0;

    // Whether a limit price is already through the touch, so that the order takes liquidity instead
    // of posting. Decided once: the fill estimate and the fee row both depend on it.
    const Px execution_bid = ctx.instrument.bbo.execution_bid_px();
    const Px execution_ask = ctx.instrument.bbo.execution_ask_px();
    const bool limit_crosses =
        !ctx.view.ticket_market && have_price &&
        ((side == Side::Buy && execution_ask > 0 && final_px >= execution_ask) ||
         (side == Side::Sell && execution_bid > 0 && final_px <= execution_bid));

    // Once a field loses focus its text snaps to the rounded value: the number in the box is the
    // number that gets signed.
    if (!px_field_active && !ctx.view.ticket_market && have_price && ctx.view.ticket_px > 0) {
        ctx.view.ticket_px = final_px;
        format_px(final_px, ctx.sz_decimals, g_prefs.px_buf, sizeof(g_prefs.px_buf));
    }
    // A USDC amount stays as typed; the Order value row shows what it rounds to in coins.
    if (!sz_field_active && final_sz != ctx.view.ticket_sz) {
        ctx.view.ticket_sz = final_sz;
        if (g_prefs.size.by != portfolio::SizeBy::Usd)
            refresh_size_buf();
    }

    // The estimated fill, from the live book. A market order sweeps; a limit order can only take
    // the depth at or better than its own limit, and the rest of it rests. Shown as two rows of
    // the summary below, with anything alarming on a line of its own under it.
    char fill_text[48] = "--";
    char slippage_text[32] = "--";
    char fill_warning[96] = "";
    const bool have_fill_model = have_price && final_sz > 0 && reference > 0;
    if (!have_fill_model) {
        // Nothing to estimate yet.
    } else if (ctx.view.ticket_market) {
        const exec::SlippageEstimate slippage =
            exec::SlippageModel::estimate(ctx.instrument.book, side, final_sz, reference);
        format_px(slippage.avg_px, ctx.sz_decimals, fill_text, sizeof(fill_text));
        // Basis points to a kScale-scaled fraction.
        format_pct(static_cast<int64_t>(slippage.slippage_bps) * (kScale / 10'000), 2,
                   slippage_text, sizeof(slippage_text));
        if (!slippage.full_fill) {
            char unfilled_disp[32];
            format_qty(slippage.unfilled, ctx.sz_decimals, unfilled_disp, sizeof(unfilled_disp));
            std::snprintf(fill_warning, sizeof(fill_warning),
                          "Book too thin: %s unfilled at visible depth", unfilled_disp);
        }
    } else if (!limit_crosses) {
        std::snprintf(fill_text, sizeof(fill_text), "rests in the book");
    } else {
        const exec::LimitFillEstimate fill = exec::SlippageModel::estimate_limit(
            ctx.instrument.book, side, final_sz, final_px, reference);
        if (fill.immediate <= 0) {
            // The quote says it crosses but the slower book feed has not caught up yet.
            std::snprintf(fill_text, sizeof(fill_text), "crosses the book");
        } else {
            format_px(fill.avg_px, ctx.sz_decimals, fill_text, sizeof(fill_text));
            format_pct(static_cast<int64_t>(fill.slippage_bps) * (kScale / 10'000), 2,
                       slippage_text, sizeof(slippage_text));
            if (fill.resting > 0) {
                char rest_disp[32], limit_disp[32];
                format_qty(fill.resting, ctx.sz_decimals, rest_disp, sizeof(rest_disp));
                format_px(final_px, ctx.sz_decimals, limit_disp, sizeof(limit_disp));
                std::snprintf(fill_warning, sizeof(fill_warning), "%s of it rests at %s", rest_disp,
                              limit_disp);
            }
        }
    }

    const Px available_mark = sizing_data_ready && ctx.portfolio.asset_data.mark > 0
                                  ? ctx.portfolio.asset_data.mark
                                  : ctx.instrument.ctx.mark_px();
    // Free collateral: `withdrawable` plus the USDC never deployed into perps, as on the Balances
    // tab. Not activeAssetData's `availableToTrade`, which on the side that closes an open position
    // counts margin the close would release.
    const Usd available_margin =
        ctx.portfolio.account_valid
            ? portfolio::free_collateral(ctx.portfolio.account, ctx.portfolio.spot,
                                         ctx.portfolio.spot_valid)
            : 0;
    const bool fee_is_taker = ctx.view.ticket_market || limit_crosses;
    const bool fee_ready = ctx.portfolio.account_valid && ctx.portfolio.fee_rates_valid;
    const int64_t fee_rate = fee_ready ? (fee_is_taker ? ctx.portfolio.fee_rates.taker_rate
                                                       : ctx.portfolio.fee_rates.maker_rate)
                                       : 0;
    const Usd estimated_fee = fee_ready ? portfolio::fee_estimate(order_value, fee_rate) : 0;

    const Qty existing_szi = current_position ? current_position->value.szi : 0;
    const Qty signed_order_szi = ctx.view.ticket_is_buy ? final_sz : -final_sz;
    const Qty resulting_szi = existing_szi + signed_order_szi;
    Px preview_entry = final_px;
    if (current_position && existing_szi != 0 && resulting_szi != 0 && signed_order_szi != 0) {
        const bool order_same_direction = (existing_szi > 0) == (signed_order_szi > 0);
        const bool result_same_direction = (existing_szi > 0) == (resulting_szi > 0);
        if (order_same_direction)
            preview_entry = blended_entry(current_position->value.entry_px, existing_szi, final_px,
                                          signed_order_szi);
        else if (result_same_direction)
            preview_entry = current_position->value.entry_px;
    }

    // The margin this order costs. An order that fills on placement nets against the position it
    // trades through; one that only rests is funded on its own, because the venue holds margin for
    // it while that position is still open.
    Usd margin_required = 0;
    if (!ctx.view.ticket_reduce_only && final_sz > 0) {
        const Qty resulting_abs = resulting_szi < 0 ? -resulting_szi : resulting_szi;
        const Qty existing_abs = existing_szi < 0 ? -existing_szi : existing_szi;
        const Px mark_px = available_mark > 0 ? available_mark : final_px;
        const bool crosses_on_placement = ctx.view.ticket_market || limit_crosses;
        // An order that only shrinks the position opens no exposure, and the venue holds nothing
        // for it whether it rests or crosses.
        const bool only_reduces = existing_szi != 0 &&
                                  (existing_szi > 0) != (signed_order_szi > 0) &&
                                  final_sz <= existing_abs;

        if (!crosses_on_placement) {
            // Resting: no netting, and priced at its own limit rather than at the mark.
            margin_required = only_reduces ? 0
                                           : portfolio::initial_margin(notional(final_px, final_sz),
                                                                       ctx.view.ticket_leverage);
        } else {
            // Filling on placement: the margin of the position it leaves behind, less what is
            // already posted against the position it trades through. Both at the mark, because the
            // venue's `margin_used` is mark-priced.
            const Usd resulting_margin = portfolio::initial_margin(notional(mark_px, resulting_abs),
                                                                   ctx.view.ticket_leverage);
            // Only margin in the same mode offsets: an isolated position's margin is not in the
            // cross pool.
            const Usd released =
                current_position && existing_szi != 0 &&
                        (current_position->value.is_cross != 0) == ctx.view.ticket_cross
                    ? current_position->value.margin_used
                    : 0;
            margin_required = std::max<Usd>(0, resulting_margin - released);
        }
    }
    const Usd maintenance_rate = portfolio::maintenance_rate_for_max_leverage(max_leverage);
    Px liquidation_px = resulting_szi != 0 && current_position && current_position->value.liq_px > 0
                            ? current_position->value.liq_px
                            : 0;
    bool liquidation_is_estimate = false;

    if (ctx.portfolio.account_valid && have_price && resulting_szi != 0 && maintenance_rate > 0) {
        const Usd resulting_value =
            notional(preview_entry, resulting_szi < 0 ? -resulting_szi : resulting_szi);
        Usd margin_available = 0;
        if (ctx.view.ticket_cross) {
            const Usd current_maintenance =
                current_position && current_position->value.is_cross
                    ? portfolio::maintenance_margin(current_position->value.position_value,
                                                    maintenance_rate)
                    : 0;
            const Usd other_maintenance = std::max<Usd>(
                0, ctx.portfolio.account.cross_maintenance_margin - current_maintenance);
            const Usd total_maintenance =
                other_maintenance +
                portfolio::maintenance_margin(resulting_value, maintenance_rate);
            // Cross equity, not account value: the latter includes isolated positions' margin,
            // which a cross position cannot draw on.
            margin_available = ctx.portfolio.account.cross_account_value - total_maintenance;
        } else {
            Usd isolated_margin = 0;
            if (current_position && !current_position->value.is_cross) {
                const bool increasing =
                    existing_szi != 0 && ((existing_szi > 0) == (signed_order_szi > 0));
                if (increasing)
                    isolated_margin = current_position->value.margin_used + margin_required;
                else if (resulting_szi != 0 && ((existing_szi > 0) == (resulting_szi > 0)))
                    isolated_margin = portfolio::initial_margin(
                        notional(current_position->value.entry_px,
                                 resulting_szi < 0 ? -resulting_szi : resulting_szi),
                        ctx.view.ticket_leverage);
                else
                    isolated_margin =
                        portfolio::initial_margin(resulting_value, ctx.view.ticket_leverage);
            } else {
                isolated_margin =
                    portfolio::initial_margin(resulting_value, ctx.view.ticket_leverage);
            }
            margin_available =
                isolated_margin - portfolio::maintenance_margin(resulting_value, maintenance_rate);
        }

        if (margin_available >= 0) {
            const Px estimate = portfolio::estimated_liquidation_price(
                preview_entry, resulting_szi, margin_available, maintenance_rate);
            if (estimate > 0) {
                liquidation_px = estimate;
                liquidation_is_estimate = true;
            }
        }
    }

    const bool signed_in = event_store().user_conn() != nullptr;
    if (ImGui::BeginTable("ticket_account_summary", 2,
                          ImGuiTableFlags_SizingStretchProp | ImGuiTableFlags_RowBg)) {
        ImGui::TableSetupColumn("label", ImGuiTableColumnFlags_WidthStretch, 0.55F);
        ImGui::TableSetupColumn("value", ImGuiTableColumnFlags_WidthStretch, 0.45F);
        const ImVec4 muted = style.Colors[ImGuiCol_TextDisabled];
        // A label and its value, the value right-aligned against the panel edge.
        auto row = [&](const char* label, const ImVec4& color, const char* text) {
            ImGui::TableNextRow();
            ImGui::TableNextColumn();
            ImGui::TextDisabled("%s", label);
            ImGui::TableNextColumn();
            const float slack = ImGui::GetContentRegionAvail().x - ImGui::CalcTextSize(text).x;
            if (slack > 0.0F)
                ImGui::SetCursorPosX(ImGui::GetCursorPosX() + slack);
            ImGui::TextColored(color, "%s", text);
        };
        char amount[48], text[96], label[48];
        auto usdc = [&](Usd value, bool fine = false) -> const char* {
            if (fine)
                format_usd_fine(value, amount, sizeof(amount));
            else
                format_usd(value, amount, sizeof(amount));
            std::snprintf(text, sizeof(text), "%s USDC", amount);
            return text;
        };
        row("Order value", kColorTextPrimary, usdc(order_value));
        row("Margin required", kColorTextPrimary, usdc(margin_required));
        row("Est. fill price", have_fill_model ? kColorTextPrimary : muted, fill_text);
        row("Est. slippage", have_fill_model ? kColorTextPrimary : muted, slippage_text);
        if (ctx.view.ticket_market && have_price) {
            // A market order is signed as a limit this far through the touch, so it cannot
            // fill at any price.
            char cap[32];
            std::snprintf(label, sizeof(label), "Worst price (%.1f%%)",
                          exec::Rounder::kDefaultSlippageBps / 100.0);
            row(label, kColorTextPrimary, format_px(signed_px, ctx.sz_decimals, cap, sizeof(cap)));
        }

        std::snprintf(label, sizeof(label), "Est. fee (%s)", fee_is_taker ? "taker" : "maker");
        // Fine precision: on a small order the fee is a fraction of a cent.
        if (fee_ready)
            row(label, estimated_fee <= 0 ? kColorBid : kColorTextPrimary,
                usdc(estimated_fee, true));
        else
            row(label, muted, signed_in ? "loading..." : "--");

        // Account-wide, as on the Balances tab. Margin required is already net of what the
        // order releases, so the two lines compare directly.
        if (ctx.portfolio.account_valid)
            row("Available margin", available_margin > 0 ? kColorTextPrimary : kColorWarning,
                usdc(available_margin));
        else
            row("Available margin", muted, signed_in ? "loading..." : "--");

        // The same pool with open P&L taken out: the USDC that is really there. Only shown
        // with positions open; flat, it equals the line above.
        if (ctx.portfolio.account_valid && ctx.portfolio.position_count > 0) {
            // All from the one account snapshot: re-marking only the unrealized leg would
            // subtract a gain the snapshot's account value does not include yet.
            Usd open_unrealized = 0;
            Usd open_cost_basis = 0;
            for (uint32_t i = 0; i < ctx.portfolio.position_count; ++i) {
                const portfolio::Position& held = ctx.portfolio.positions[i];
                open_unrealized += held.value.unrealized_pnl;
                open_cost_basis += portfolio::position_cost_basis(held.value);
            }
            row("USDC (cash)", muted,
                usdc(portfolio::cash_collateral(
                    available_margin, ctx.portfolio.account.account_value, open_unrealized,
                    open_cost_basis, ctx.portfolio.spot, ctx.portfolio.spot_valid)));
            if (ImGui::IsItemHovered())
                ImGui::SetTooltip(
                    "Available margin with open P&L stripped out: what would still be\n"
                    "free to trade if every open position were marked back to its entry.\n"
                    "The line above is what the venue will let an order through on; this\n"
                    "one is the money that is really in the account.");
        }

        if (max_qty > 0) {
            // A notional, so it can be many times the available margin. On the side opposing
            // an open position it also covers flattening it.
            const bool includes_close =
                existing_szi != 0 && (existing_szi > 0) != ctx.view.ticket_is_buy;
            char qty[32];
            std::snprintf(label, sizeof(label), "Max %s %ux%s",
                          ctx.view.ticket_is_buy ? "buy" : "sell", ctx.view.ticket_leverage,
                          includes_close ? " +close" : "");
            std::snprintf(text, sizeof(text), "%s %s",
                          format_qty(max_qty, ctx.sz_decimals, qty, sizeof(qty)), coin_name);
            row(label, kColorTextPrimary, text);
            if (ImGui::IsItemHovered())
                ImGui::SetTooltip(
                    "%s of notional at the mark.%s",
                    usdc(available_mark > 0 ? notional(available_mark, max_qty) : 0),
                    includes_close ? "\nIncludes closing the open position: this size flattens it\n"
                                     "and opens the other way with the margin that frees up."
                                   : "");
        }

        char liq[32];
        row(liquidation_is_estimate ? "Est. liquidation" : "Liquidation price",
            liquidation_px > 0 ? kColorWarning : muted,
            liquidation_px > 0 ? format_px(liquidation_px, ctx.sz_decimals, liq, sizeof(liq))
                               : "--");
        ImGui::EndTable();
    }

    // A stop at or past the liquidation price never triggers: the venue liquidates first. Judged on
    // the position the stop would protect.
    ImGui::PushTextWrapPos(0.0F);
    if (fill_warning[0] != '\0')
        ImGui::TextColored(kColorWarning, "%s", fill_warning);
    if (sl_leg.valid &&
        portfolio::stop_beyond_liquidation(sl_leg.trigger, liquidation_px, resulting_szi)) {
        char sl_disp[32], liq_disp[32];
        format_px(sl_leg.trigger, ctx.sz_decimals, sl_disp, sizeof(sl_disp));
        format_px(liquidation_px, ctx.sz_decimals, liq_disp, sizeof(liq_disp));
        ImGui::TextColored(kColorWarning,
                           "Stop %s is past the %sliquidation price %s -- you are liquidated "
                           "before the stop can trigger",
                           sl_disp, liquidation_is_estimate ? "estimated " : "", liq_disp);
    }
    ImGui::PopTextWrapPos();

    const bool account_blocked = !ctx.portfolio.account_valid;
    const bool account_data_loading =
        ctx.portfolio.account_valid && !sizing_data_ready && !ctx.view.ticket_reduce_only;
    // New margin plus the opening fee must fit in free margin, since the fee comes out of the same
    // collateral. An order that needs no new margin is never blocked on margin: it is the way out
    // of a fully committed account.
    const Usd margin_and_fee = margin_required > 0 ? margin_required + estimated_fee : 0;
    const bool available_blocked = ctx.portfolio.account_valid && !ctx.view.ticket_reduce_only &&
                                   have_price && margin_required > 0 &&
                                   margin_and_fee > available_margin;
    const bool max_trade_blocked =
        sizing_data_ready && !ctx.view.ticket_reduce_only && max_qty > 0 && final_sz > max_qty;
    // Why the button is disabled, if it is: shown on the line under it.
    char blocked[160] = "";
    bool blocked_is_error = false;
    bool blocked_is_hint = false;  // nothing is wrong, something is just not filled in yet
    if (account_blocked) {
        std::snprintf(
            blocked, sizeof(blocked), "%s",
            signed_in ? "Loading the account -- orders paused." : "Connect an account to trade.");
    } else if (account_data_loading) {
        std::snprintf(blocked, sizeof(blocked),
                      "Loading account limits -- opening orders are paused.");
    } else if (!have_price) {
        std::snprintf(blocked, sizeof(blocked), "%s",
                      ctx.view.ticket_market ? "Waiting for a quote." : "Enter a price.");
        blocked_is_hint = true;
    } else if (final_sz <= 0) {
        std::snprintf(blocked, sizeof(blocked), "Enter a size.");
        blocked_is_hint = true;
    } else if (available_blocked) {
        char excess_value[32];
        format_usd(margin_and_fee - available_margin, excess_value, sizeof(excess_value));
        std::snprintf(blocked, sizeof(blocked), "Needs %s USDC more margin than is available.",
                      excess_value);
        blocked_is_error = true;
    } else if (max_trade_blocked) {
        char excess_qty[32], excess_value[32];
        const Qty excess_size = final_sz - max_qty;
        format_qty(excess_size, ctx.sz_decimals, excess_qty, sizeof(excess_qty));
        format_usd(notional(final_px, excess_size), excess_value, sizeof(excess_value));
        std::snprintf(blocked, sizeof(blocked), "Over the maximum order size by %s (%s USDC).",
                      excess_qty, excess_value);
        blocked_is_error = true;
    } else if (tpsl_blocked) {
        std::snprintf(blocked, sizeof(blocked),
                      "Fix or clear the %s trigger: the venue rejects the whole order otherwise.",
                      (tp_leg.present && !tp_leg.valid) ? "take profit" : "stop loss");
        blocked_is_error = true;
    }

    // Nothing is gated locally beyond missing inputs and the venue's own arithmetic. Its rejection
    // of anything else shows on the note line.
    const bool submit_blocked = !have_price || final_sz <= 0 || account_blocked ||
                                account_data_loading || available_blocked || max_trade_blocked ||
                                tpsl_blocked;

    // Back up to the place reserved for the button.
    const ImVec2 end_pos = ImGui::GetCursorScreenPos();
    ImGui::SetCursorScreenPos(submit_pos);
    ImGui::BeginDisabled(submit_blocked);
    // The "##" suffix matters: the side selector above carries the same two labels, and without it
    // the two buttons would share an ImGui id.
    const char* label =
        ctx.view.ticket_is_buy ? "Buy / Long##ticket_submit" : "Sell / Short##ticket_submit";
    const ImVec4 submit_fill = ctx.view.ticket_is_buy ? kColorBid : kColorAsk;
    if (ticket_button(label, ImVec2(panel_w, submit_h), submit_fill, kColorBg)) {
        pc_order main_order{};
        main_order.asset = ctx.instrument.asset;
        main_order.is_buy = ctx.view.ticket_is_buy ? 1 : 0;
        main_order.reduce_only = ctx.view.ticket_reduce_only ? 1 : 0;
        main_order.tif = ctx.view.ticket_market ? PC_TIF_IOC : PC_TIF_GTC;
        main_order.tpsl = PC_TPSL_NONE;
        main_order.limit_px = signed_px;
        main_order.sz = final_sz;

        pc_order_req req{};
        req.n_orders = 0;
        req.orders[req.n_orders++] = main_order;

        // The legs were resolved above from the price the preview showed, so the trigger sent is
        // the one displayed.
        if (g_prefs.tpsl_enabled && (tp_leg.valid || sl_leg.valid)) {
            req.grouping = PC_GROUP_NORMAL_TPSL;
            auto attach = [&](const TpSlLeg& leg, uint8_t kind) {
                if (!leg.valid || req.n_orders >= 4)
                    return;
                pc_order child{};
                child.asset = ctx.instrument.asset;
                child.is_buy = !ctx.view.ticket_is_buy;  // opposite side, reduce-only
                child.reduce_only = 1;
                child.tif = PC_TIF_GTC;
                child.tpsl = kind;
                child.trigger_px = leg.trigger;
                child.is_market_trigger = g_prefs.tpsl_limit ? 0 : 1;
                // A limit leg rests at its trigger. A market leg's limit is the venue's slippage
                // bound once it fires, so it is padded like a market order.
                child.limit_px =
                    g_prefs.tpsl_limit
                        ? leg.trigger
                        : exec::Rounder::marketable_px(
                              leg.trigger, ctx.view.ticket_is_buy ? Side::Sell : Side::Buy,
                              precision);
                child.sz = final_sz;
                req.orders[req.n_orders++] = child;
            };
            attach(tp_leg, PC_TPSL_TP);
            attach(sl_leg, PC_TPSL_SL);
        } else {
            req.grouping = PC_GROUP_NA;
        }

        app::UiCommand cmd{};
        cmd.kind = app::UiCommandKind::PlaceOrder;
        cmd.asset = ctx.instrument.asset;
        cmd.order = req;
        char qty_disp[32], px_disp[32];
        format_qty(final_sz, ctx.sz_decimals, qty_disp, sizeof(qty_disp));
        format_px(signed_px, ctx.sz_decimals, px_disp, sizeof(px_disp));
        const uint8_t child_legs = static_cast<uint8_t>(req.n_orders - 1);
        if (ctx.bridge.push_command(cmd)) {
            std::snprintf(g_prefs.submit_note, sizeof(g_prefs.submit_note),
                          "Sent: %s %s %s @ %s%s%s", ctx.view.ticket_is_buy ? "buy" : "sell",
                          qty_disp, coin_name, px_disp, ctx.view.ticket_market ? " (market)" : "",
                          child_legs > 0 ? " + TP/SL" : "");
            g_prefs.submit_note_error = false;
            // The size is cleared once the order is away, or the ticket would preview a second
            // identical order against margin the first one now holds.
            ctx.view.ticket_sz = 0;
            g_prefs.size = {};
            g_prefs.sz_buf[0] = '\0';
            g_prefs.pct_slider = 0.0F;
            event_store().note_local(g_prefs.submit_note, 0);
        } else {
            std::snprintf(g_prefs.submit_note, sizeof(g_prefs.submit_note),
                          "Not sent: command queue full -- try again");
            g_prefs.submit_note_error = true;
            event_store().note_local("command queue full -- order not sent, try again", 2);
        }
        g_prefs.submit_note_ms = ctx.now_ms;
    }
    ImGui::EndDisabled();

    // New warnings and errors are mirrored into the note, after the submit handler so that a
    // rejection outranks the "Sent" line.
    const uint64_t pushed = event_store().toasts_pushed();
    const uint64_t have = event_store().toast_count();
    if (pushed > g_prefs.seen_toasts) {
        // Only toasts still held can be read back; older ones are skipped.
        const uint64_t first =
            pushed - have > g_prefs.seen_toasts ? pushed - have : g_prefs.seen_toasts;
        for (uint64_t n = first; n < pushed; ++n) {
            const ToastRow& t = event_store().toast_at(static_cast<size_t>(n - (pushed - have)));
            if (t.severity == 0)
                continue;  // info; the "Sent" line already covers the only one this panel emits
            std::snprintf(g_prefs.submit_note, sizeof(g_prefs.submit_note), "%s", t.text);
            g_prefs.submit_note_error = true;
            g_prefs.submit_note_ms = ctx.now_ms;
        }
    }
    g_prefs.seen_toasts = pushed;

    // The line under the button: what was just sent or refused while that is news, otherwise
    // why the button is disabled. "Sent" means the order left this panel, not that the venue
    // accepted it.
    constexpr uint64_t kSubmitNoteMs = 6'000;
    if (g_prefs.submit_note[0] != '\0' && ctx.now_ms - g_prefs.submit_note_ms > kSubmitNoteMs)
        g_prefs.submit_note[0] = '\0';
    const bool show_note = g_prefs.submit_note[0] != '\0';
    if (show_note || blocked[0] != '\0') {
        const ImVec4& color = show_note ? (g_prefs.submit_note_error ? kColorAsk : kColorBid)
                              : blocked_is_error ? kColorAsk
                              : blocked_is_hint  ? kColorTextMuted
                                                 : kColorWarning;
        ImGui::SetCursorScreenPos(status_pos);
        ImGui::PushClipRect(status_pos, ImVec2(status_pos.x + panel_w, status_pos.y + status_h),
                            true);
        ImGui::PushTextWrapPos(0.0F);
        ImGui::TextColored(color, "%s", show_note ? g_prefs.submit_note : blocked);
        ImGui::PopTextWrapPos();
        ImGui::PopClipRect();
    }
    // Hand the cursor back to the end of the panel. The empty item is what tells ImGui the
    // position is a real one.
    ImGui::SetCursorScreenPos(ImVec2(end_pos.x, end_pos.y - style.ItemSpacing.y));
    ImGui::Dummy(ImVec2(0.0F, 0.0F));

    ImGui::End();
}

}  // namespace pc::ui
