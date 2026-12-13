// The account's tables: resting orders, fills, funding payments and order history.
#include <imgui.h>

#include <cstdio>
#include <iterator>

#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/order_label.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/ui_event_store.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

using ull = unsigned long long;

constexpr float kStatGap = 22.0F;  // between the figures of a summary strip

// What a fill did to the position, as the venue reports it: the side alone cannot say whether
// a sell opened a short or closed a long.
const char* fill_direction(const FillRow& fill) noexcept {
    static constexpr const char* kNames[] = {
        nullptr,        "Open Long",    "Close Long", "Open Short", "Close Short",
        "Long > Short", "Short > Long", "Liquidated", "Buy",        "Sell"};
    const char* name = fill.dir < std::size(kNames) ? kNames[fill.dir] : nullptr;
    return name != nullptr ? name : fill.is_buy ? "Buy" : "Sell";
}

// Green for what grows a long, red for the mirror. Closes are neutral: whether one was good
// is the P&L column's to say.
const ImVec4& fill_color(const FillRow& fill) noexcept {
    switch (fill.dir) {
        case PC_DIR_CLOSE_LONG:
        case PC_DIR_CLOSE_SHORT:
            return kColorTextPrimary;
        case PC_DIR_LIQUIDATION:
            return kColorWarning;
        case PC_DIR_OPEN_LONG:
        case PC_DIR_SHORT_TO_LONG:
            return kColorBid;
        case PC_DIR_OPEN_SHORT:
        case PC_DIR_LONG_TO_SHORT:
            return kColorAsk;
        default:
            return fill.is_buy ? kColorBid : kColorAsk;
    }
}

const char* status_text(uint16_t status) noexcept {
    static constexpr const char* kNames[] = {"Unknown",   "Open",     "Filled",         "Canceled",
                                             "Triggered", "Rejected", "Margin Canceled"};
    return status < std::size(kNames) ? kNames[status] : "Unknown";
}

// The price cell of an order. A market trigger's limit is only a slippage bound far from the
// market, so it is not shown as if the order aimed for it; the trigger column says where the
// order really rests.
void order_price_cell(const OrderRow& order, uint8_t sz_decimals) {
    char buf[32];
    if (order.is_trigger && order.is_market_trigger)
        cell("Market", &kColorTextMuted);
    else
        cell(order.px > 0 ? format_px(order.px, sz_decimals, buf, sizeof(buf)) : nullptr);
}

void trigger_cell(const OrderRow& order, uint8_t sz_decimals) {
    char buf[64];
    trigger_condition(order, sz_decimals, buf, sizeof(buf));
    cell(buf, !order.is_trigger          ? &kColorTextMuted
              : order.tpsl == PC_TPSL_TP ? &kColorBid
                                         : &kColorWarning);
}

// Begins a history window. False (after ending it) when the window is hidden, or when there
// is nothing to list, in which case `empty` is shown instead.
bool begin_history(const char* window, size_t rows, const char* empty) {
    if (ImGui::Begin(window) && rows > 0)
        return true;
    if (rows == 0)
        ImGui::TextDisabled("%s", empty);
    ImGui::End();
    return false;
}

}  // namespace

void draw_open_orders(PanelContext& ctx) {
    const UiEventStore& events = event_store();
    if (!ImGui::Begin(kWindowOpenOrders)) {
        ImGui::End();
        return;
    }
    const size_t n = events.open_order_count();
    ImGui::BeginDisabled(n == 0);
    if (ImGui::Button("Cancel All")) {
        app::UiCommand command{};
        command.kind = app::UiCommandKind::CancelAll;
        send_command(ctx, command);
    }
    ImGui::EndDisabled();
    ImGui::Separator();
    if (n == 0) {
        ImGui::TextDisabled("No resting orders.");
    } else if (begin_table("open_orders",
                           {"Market", "Order ID", "Type", "Direction", "Price", "Trigger Condition",
                            "Size", "Orig Size", "Reduce Only", ""},
                           ImGuiTableFlags_ScrollX)) {
        for_visible_rows(n, [&](size_t i) {
            const OrderRow& order = events.open_order_at(i);
            const AssetLabel asset = lookup_asset(ctx.universe, order.asset, ctx.sz_decimals);
            char buf[32];
            cell(asset.coin);
            std::snprintf(buf, sizeof(buf), "%llu", static_cast<ull>(order.oid));
            cell(buf);
            cell(type_text(order));
            cell(direction_text(order), order.is_buy ? &kColorBid : &kColorAsk);
            order_price_cell(order, asset.sz_decimals);
            trigger_cell(order, asset.sz_decimals);
            cell(order_size_text(order, asset.sz_decimals, buf, sizeof(buf)));
            cell(order.orig_sz > 0 ? format_qty(order.orig_sz, asset.sz_decimals, buf, sizeof(buf))
                                   : nullptr);
            cell(order.reduce_only ? "Yes" : nullptr);
            ImGui::TableNextColumn();
            if (ImGui::SmallButton("Cancel") && order.asset != PC_ASSET_NONE) {
                app::UiCommand command{};
                command.kind = app::UiCommandKind::CancelOrder;
                command.asset = order.asset;  // the order's own market, not the one on screen
                command.oid = order.oid;
                send_command(ctx, command);
            }
        });
        ImGui::EndTable();
    }
    ImGui::End();
}

void draw_fills(PanelContext& ctx) {
    const UiEventStore& events = event_store();
    const size_t n = events.fill_count();
    if (!begin_history(kWindowFills, n, "No trades yet."))
        return;
    char buf[48];
    const RealizedRow& realized = events.realized_total();
    const float slot = text_width("-$000,000.00");
    stat("Realized", slot, realized.pnl >= 0 ? kColorBid : kColorAsk,
         format_usd_fine(realized.pnl, buf, sizeof(buf)));
    ImGui::SameLine(0.0F, kStatGap);
    stat("Fees", slot, kColorTextPrimary, format_usd_fine(realized.fees, buf, sizeof(buf)));
    ImGui::SameLine(0.0F, kStatGap);
    ImGui::TextDisabled("%u fills", realized.fills);
    ImGui::Separator();
    if (begin_table("fills", {"Time", "Market", "Direction", "Price", "Size", "Trade Value", "Fee",
                              "Closed PnL"})) {
        for_visible_rows(n, [&](size_t i) {
            const FillRow& fill = events.fill_at(i);
            const AssetLabel asset = lookup_asset(ctx.universe, fill.asset, ctx.sz_decimals);
            cell(format_time_ms(fill.time_ms, buf, sizeof(buf)));
            cell(asset.coin);
            cell(fill_direction(fill), &fill_color(fill));
            if (ImGui::IsItemHovered())
                ImGui::SetTooltip("%s  |  order %llu  |  trade %llu",
                                  fill.is_taker ? "Taker" : "Maker", static_cast<ull>(fill.oid),
                                  static_cast<ull>(fill.tid));
            cell(format_px(fill.px, asset.sz_decimals, buf, sizeof(buf)));
            ImGui::TableNextColumn();
            ImGui::Text("%s %s", format_qty(fill.qty, asset.sz_decimals, buf, sizeof(buf)),
                        asset.coin);
            cell(format_usd(notional(fill.px, fill.qty), buf, sizeof(buf)));
            cell(format_usd_fine(fill.fee, buf, sizeof(buf)));
            // An opening fill closes nothing; "$0.00" there would read as a break-even trade.
            const bool closes = fill.closed_pnl != 0 || fill.dir == PC_DIR_CLOSE_LONG ||
                                fill.dir == PC_DIR_CLOSE_SHORT;
            cell(closes ? format_usd_fine(fill.closed_pnl, buf, sizeof(buf)) : nullptr,
                 fill.closed_pnl >= 0 ? &kColorBid : &kColorAsk);
            if (closes && ImGui::IsItemHovered()) {
                char net[32];
                ImGui::SetTooltip("Before this fill's fee. Net: %s",
                                  format_usd_fine(fill.closed_pnl - fill.fee, net, sizeof(net)));
            }
        });
        ImGui::EndTable();
    }
    ImGui::End();
}

void draw_funding(PanelContext& ctx) {
    const UiEventStore& events = event_store();
    if (!ImGui::Begin(kWindowFunding)) {
        ImGui::End();
        return;
    }
    char buf[48];
    if (ctx.instrument.valid()) {
        const int64_t rate = ctx.instrument.ctx.funding_rate_1e8();
        const auto seconds = static_cast<unsigned>(ms_to_next_funding(ctx.now_ms) / 1000);
        stat("Current rate", text_width("-0.0000%"), rate >= 0 ? kColorBid : kColorAsk,
             format_pct(rate, 4, buf, sizeof(buf)));
        ImGui::SameLine(0.0F, kStatGap);
        std::snprintf(buf, sizeof(buf), "%02u:%02u:%02u", seconds / 3600, seconds / 60 % 60,
                      seconds % 60);
        stat("Next in", text_width("00:00:00"), seconds <= 60 ? kColorWarning : kColorTextPrimary,
             buf);
        ImGui::SameLine(0.0F, kStatGap);
    }
    const Usd net = events.funding_total();
    stat("Net paid/received", text_width("-$000,000.00"), net >= 0 ? kColorBid : kColorAsk,
         format_usd_fine(net, buf, sizeof(buf)));
    ImGui::Separator();

    const size_t n = events.funding_count();
    if (n == 0) {
        ImGui::TextDisabled("No funding payments in the last 30 days.");
    } else if (begin_table("funding", {"Time", "Market", "Size", "Side", "Payment", "Rate"})) {
        for_visible_rows(n, [&](size_t i) {
            const FundingRow& row = events.funding_at(i);
            const AssetLabel asset = lookup_asset(ctx.universe, row.asset, ctx.sz_decimals);
            cell(format_time_ms(row.time_ms, buf, sizeof(buf)));
            cell(asset.coin);
            ImGui::TableNextColumn();
            ImGui::Text(
                "%s %s",
                format_qty(row.szi < 0 ? -row.szi : row.szi, asset.sz_decimals, buf, sizeof(buf)),
                asset.coin);
            cell(row.szi >= 0 ? "Long" : "Short", row.szi >= 0 ? &kColorBid : &kColorAsk);
            // Signed as the venue reports it: green is money in, red is money out.
            cell(format_usd_fine(row.usdc, buf, sizeof(buf)),
                 row.usdc >= 0 ? &kColorBid : &kColorAsk);
            cell(format_pct(row.rate_1e8, 4, buf, sizeof(buf)));
        });
        ImGui::EndTable();
    }
    ImGui::End();
}

void draw_order_history(PanelContext& ctx) {
    const UiEventStore& events = event_store();
    const size_t n = events.history_count();
    if (!begin_history(kWindowOrderHistory, n, "No finished orders yet."))
        return;
    if (begin_table("order_history",
                    {"Time", "Type", "Market", "Direction", "Size", "Filled", "Price",
                     "Reduce Only", "Trigger Condition", "Status", "Order ID"},
                    ImGuiTableFlags_ScrollX)) {
        for_visible_rows(n, [&](size_t i) {
            const OrderRow& order = events.history_at(i);
            const AssetLabel asset = lookup_asset(ctx.universe, order.asset, ctx.sz_decimals);
            // On a finished order `sz` is what was left unfilled.
            const Qty size = order.orig_sz > 0 ? order.orig_sz : order.sz;
            const Qty filled = order.orig_sz >= order.sz ? order.orig_sz - order.sz : 0;
            char buf[48];
            cell(format_time_ms(order.time_ms, buf, sizeof(buf)));
            cell(type_text(order));
            cell(asset.coin);
            cell(direction_text(order), order.is_buy ? &kColorBid : &kColorAsk);
            cell(size > 0 ? format_qty(size, asset.sz_decimals, buf, sizeof(buf)) : nullptr);
            cell(filled > 0 ? format_qty(filled, asset.sz_decimals, buf, sizeof(buf)) : nullptr);
            order_price_cell(order, asset.sz_decimals);
            cell(order.reduce_only ? "Yes" : nullptr);
            trigger_cell(order, asset.sz_decimals);
            const bool bad =
                order.status == PC_ORD_REJECTED || order.status == PC_ORD_MARGIN_CANCELED;
            cell(status_text(order.status), bad ? &kColorAsk : &kColorTextPrimary);
            if (order.err[0] != '\0' && ImGui::IsItemHovered())
                ImGui::SetTooltip("%s", order.err);
            std::snprintf(buf, sizeof(buf), "%llu", static_cast<ull>(order.oid));
            cell(order.oid != 0 ? buf : nullptr);  // refused before the venue assigned one
        });
        ImGui::EndTable();
    }
    ImGui::End();
}

}  // namespace pc::ui
