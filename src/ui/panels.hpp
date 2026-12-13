#pragma once
// The panels. Each is a free function that draws its own docked window once per frame from
// the frame's snapshots; anything the user asks for leaves through PanelContext::bridge as a
// command for the engine.
#include <imgui.h>

#include <cstdint>
#include <initializer_list>

#include "app/ui_bridge.hpp"
#include "core/units.hpp"
#include "md/market_store.hpp"
#include "parsec/parsec.h"
#include "ui/ui_event_store.hpp"

namespace pc::ui {

// View preferences shared between panels. UI thread only; not saved between runs.
struct ViewState {
    uint32_t active_asset{PC_ASSET_NONE};
    uint8_t interval{PC_IV_1M};  // chart timeframe
    bool chart_log_scale{};
    int book_aggregation{};  // index into the book panel's price-step choices
    bool book_size_in_usd{};
    // The order ticket. `ticket_px` and `ticket_sz` are what was typed; what gets signed is
    // rounded to the venue's precision first.
    Px ticket_px{};
    Qty ticket_sz{};
    bool ticket_is_buy{true};
    bool ticket_reduce_only{};
    bool ticket_market{};
    uint32_t ticket_leverage{1};
    bool ticket_cross{true};
    // A price clicked in the book, waiting for the ticket to pick it up.
    bool price_pick_pending{};
    Px picked_px{};
    // Set by a panel to bring back the account dialog after it was put off.
    bool account_dialog_requested{};
};

// Everything a panel may read this frame. All panels in a frame see the same snapshots.
struct PanelContext {
    const app::InstrumentSnapshot& instrument;
    const app::AssetUniverseSnapshot& universe;
    const app::PortfolioSnapshot& portfolio;
    // The selected asset's candle and trade history, read in place through copy_recent().
    // Null until market data has arrived for it.
    const md::AssetMarket* market;
    app::UiBridge& bridge;
    ViewState& view;
    uint64_t now_ms{};
    uint8_t sz_decimals{};  // of the selected asset
    bool mainnet{};
    int auth{};  // PC_AUTH_*
};

// The instrument strip is a fixed header: two lines of text and its padding.
inline float instrument_strip_height() {
    const ImGuiStyle& style = ImGui::GetStyle();
    return style.WindowPadding.y * 2.0F + ImGui::GetTextLineHeight() * 2.0F + style.ItemSpacing.y;
}

// Funding settles hourly on the hour (UTC); the wire carries no next-funding time.
inline uint64_t ms_to_next_funding(uint64_t now_ms) noexcept {
    constexpr uint64_t kHourMs = 60ULL * 60ULL * 1000ULL;
    return kHourMs - now_ms % kHourMs;
}

// Queues a command for the engine, leaving a notice if the queue is full.
inline bool send_command(PanelContext& ctx, const app::UiCommand& command) {
    if (ctx.bridge.push_command(command))
        return true;
    event_store().note_local("command queue full -- not sent, try again", 2);
    return false;
}

// A bordered, resizable, scrolling table with a fixed header row.
inline bool begin_table(const char* id, std::initializer_list<const char*> columns,
                        ImGuiTableFlags extra = 0) {
    if (!ImGui::BeginTable(
            id, static_cast<int>(columns.size()),
            ImGuiTableFlags_Borders | ImGuiTableFlags_Resizable | ImGuiTableFlags_ScrollY | extra))
        return false;
    ImGui::TableSetupScrollFreeze(0, 1);
    for (const char* column : columns)
        ImGui::TableSetupColumn(column);
    ImGui::TableHeadersRow();
    return true;
}

// Runs `row(i)` for those rows of an `n`-row table that are on screen, so a long history
// costs no more to draw than a short one.
template <class Fn>
void for_visible_rows(size_t n, Fn&& row) {
    ImGuiListClipper clipper;
    clipper.Begin(static_cast<int>(n));
    while (clipper.Step()) {
        for (int i = clipper.DisplayStart; i < clipper.DisplayEnd; ++i) {
            ImGui::TableNextRow();
            ImGui::PushID(i);
            row(static_cast<size_t>(i));
            ImGui::PopID();
        }
    }
}

// The next cell of the current row. A null text draws a muted "--".
inline void cell(const char* text, const ImVec4* color = nullptr) {
    ImGui::TableNextColumn();
    if (text == nullptr)
        ImGui::TextDisabled("--");
    else if (color != nullptr)
        ImGui::TextColored(*color, "%s", text);
    else
        ImGui::TextUnformatted(text);
}

void draw_menu_bar_status(PanelContext& ctx);  // network, connections and the account button
void draw_instruments(PanelContext& ctx);
void draw_chart(PanelContext& ctx);
void draw_book(PanelContext& ctx);
void draw_trades(PanelContext& ctx);
void draw_ticket(PanelContext& ctx);
void draw_positions(PanelContext& ctx);
void draw_open_orders(PanelContext& ctx);
void draw_balances(PanelContext& ctx);
void draw_fills(PanelContext& ctx);
void draw_funding(PanelContext& ctx);
void draw_order_history(PanelContext& ctx);
void draw_status(PanelContext& ctx);

}  // namespace pc::ui
