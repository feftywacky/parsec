#include <imgui.h>

#include <cstdint>
#include <cstdio>

#include "md/market_store.hpp"
#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/panels.hpp"
#include "ui/position_levels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/chart.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

constexpr const char* kIntervalLabels[PC_IV_COUNT] = {"1s",  "5s",  "10s", "30s", "1m", "5m",
                                                      "15m", "30m", "1h",  "4h",  "D"};

// Where copy_recent() puts the series each frame; too large for the stack.
pc_candle g_candles[md::CandleSeries::kCapacity];

// A spinner and a line of text filling the rest of the panel, while a timeframe or
// instrument switch waits for its history: the two or three live candles held until then
// would read as a broken chart.
void draw_loading(const char* text) {
    const ImVec2 origin = ImGui::GetCursorScreenPos();
    const ImVec2 avail = ImGui::GetContentRegionAvail();
    if (avail.x <= 0.0F || avail.y <= 0.0F)
        return;
    constexpr float kRadius = 13.0F;
    const ImVec2 centre(origin.x + avail.x * 0.5F, origin.y + avail.y * 0.5F - 10.0F);
    const float start = static_cast<float>(ImGui::GetTime()) * 3.0F;
    const ImU32 color = ImGui::GetColorU32(ImGuiCol_TextDisabled);
    ImDrawList* dl = ImGui::GetWindowDrawList();
    dl->PathArcTo(centre, kRadius, start, start + 3.14159265F * 1.4F, 24);
    dl->PathStroke(color, ImDrawFlags_None, 2.5F);
    dl->AddText(ImVec2(centre.x - ImGui::CalcTextSize(text).x * 0.5F, centre.y + kRadius + 10.0F),
                color, text);
    ImGui::Dummy(avail);
}

// A toolbar button, lit while `on`.
bool toolbar_button(const char* label, bool on) {
    if (on)
        ImGui::PushStyleColor(ImGuiCol_Text, kColorAccent);
    const bool clicked = ImGui::SmallButton(label);
    if (on)
        ImGui::PopStyleColor();
    return clicked;
}

void toolbar_toggle(const char* label, bool* value) {
    ImGui::SameLine(0.0F, 3.0F);
    if (toolbar_button(label, *value))
        *value = !*value;
}

// The account's price levels on this asset: the position's entry and liquidation, and every
// resting order.
struct Levels {
    static constexpr size_t kMax = 24;
    ChartLevel items[kMax];
    size_t count{};

    void add(Px price, const ImVec4& color, int rank, const char* name, const char* detail = "",
             float thickness = 1.0F) noexcept {
        if (count >= kMax || price <= 0)
            return;
        ChartLevel& level = items[count++];
        level.price = price;
        level.color = color;
        level.rank = rank;
        level.thickness = thickness;
        std::snprintf(level.label, sizeof(level.label), "%s%s%s", name,
                      detail[0] != '\0' ? " " : "", detail);
    }
};

void collect_levels(const PanelContext& ctx, Levels& levels) {
    char size[32];
    if (const portfolio::Position* held = find_position(ctx.portfolio, ctx.instrument.asset)) {
        const pc_position& p = held->value;
        // Entry is a reference line, so it is neutral rather than long/short coloured.
        levels.add(p.entry_px, kColorTextPrimary, 2, p.szi < 0 ? "SHORT" : "LONG",
                   format_qty(p.szi < 0 ? -p.szi : p.szi, ctx.sz_decimals, size, sizeof(size)));
        // Heavier: the one level that marks the position ceasing to exist. "EST" when it is
        // this client's estimate rather than the venue's figure, as in the positions table.
        bool is_estimate = false;
        const Px liq = liquidation_px(
            p, ctx.portfolio, lookup_asset(ctx.universe, held->asset).max_leverage, &is_estimate);
        levels.add(liq, kColorAsk, 3, is_estimate ? "LIQ EST" : "LIQ", "", 2.0F);
    }
    for (size_t i = 0; i < event_store().open_order_count(); ++i) {
        const OrderRow& order = event_store().open_order_at(i);
        if (order.asset != ctx.instrument.asset)
            continue;
        const bool tp = order.tpsl == PC_TPSL_TP, sl = order.tpsl == PC_TPSL_SL;
        // A trigger order rests at its trigger; `px` is the limit it becomes once it fires,
        // which for a market trigger is deliberately far from the market. A take-profit is
        // coloured as the winning side and a stop as a warning, whichever way they trade.
        levels.add(order.is_trigger ? order.trigger_px : order.px,
                   tp             ? kColorBid
                   : sl           ? kColorWarning
                   : order.is_buy ? kColorBid
                                  : kColorAsk,
                   4,
                   tp             ? "TP"
                   : sl           ? "SL"
                   : order.is_buy ? "BUY"
                                  : "SELL",
                   order.sz > 0 ? format_qty(order.sz, ctx.sz_decimals, size, sizeof(size)) : "");
    }
}

}  // namespace

void draw_chart(PanelContext& ctx) {
    static ChartState chart{};
    // The chart owns its window: no scrollbar, and the wheel zooms.
    if (!ImGui::Begin(kWindowChart, nullptr,
                      ImGuiWindowFlags_NoScrollbar | ImGuiWindowFlags_NoScrollWithMouse)) {
        ImGui::End();
        return;
    }

    // Timeframes. Every series the session has loaded stays cached, so switching back to one
    // is instant.
    for (uint8_t iv = 0; iv < PC_IV_COUNT; ++iv) {
        if (iv != 0)
            ImGui::SameLine(0.0F, 3.0F);
        if (!toolbar_button(kIntervalLabels[iv], ctx.view.interval == iv))
            continue;
        ctx.view.interval = iv;
        app::UiCommand command{};
        command.kind = app::UiCommandKind::SetInterval;
        command.asset = ctx.instrument.asset;
        command.interval = iv;
        send_command(ctx, command);
    }

    ImGui::SameLine(0.0F, 14.0F);
    ImGui::SetNextItemWidth(92.0F);
    // SmallButton's frame, so the toolbar sits on one baseline.
    ImGui::PushStyleVar(ImGuiStyleVar_FramePadding, ImVec2(ImGui::GetStyle().FramePadding.x, 0.0F));
    const bool style_open =
        ImGui::BeginCombo("##style", chart_style_label(chart.style), ImGuiComboFlags_HeightSmall);
    ImGui::PopStyleVar();
    if (style_open) {
        for (int i = 0; i < static_cast<int>(ChartStyle::kCount); ++i) {
            const ChartStyle style = static_cast<ChartStyle>(i);
            if (ImGui::Selectable(chart_style_label(style), chart.style == style))
                chart.style = style;
        }
        ImGui::EndCombo();
    }
    ImGui::SameLine(0.0F, 7.0F);
    toolbar_toggle("log", &ctx.view.chart_log_scale);
    chart.log_price = ctx.view.chart_log_scale;
    toolbar_toggle("vol", &chart.show_volume);
    toolbar_toggle("auto", &chart.auto_price);        // the price axis re-fits the bars on screen
    toolbar_toggle("measure", &chart.measure.armed);  // one drag; shift+drag does the same
    ImGui::SameLine(0.0F, 3.0F);
    if (ImGui::SmallButton("reset"))
        reset_chart_view(chart);

    if (ctx.market == nullptr || !ctx.instrument.valid()) {
        ImGui::TextDisabled("waiting for market data...");
        ImGui::End();
        return;
    }
    const char* interval_label = kIntervalLabels[ctx.view.interval];
    const size_t n =
        ctx.market->candles[ctx.view.interval].copy_recent(g_candles, md::CandleSeries::kCapacity);

    // A switch of coin or timeframe fetches history that takes up to a couple of seconds to
    // land. Until it does (or a time limit passes: a thin market may never have this many
    // bars) the chart waits rather than framing itself on a lone live bar. Sub-minute series
    // are built from live trades and have no history to wait for.
    constexpr size_t kMinBars = 120;
    constexpr double kBackfillTimeoutS = 4.0;
    static uint8_t loading_interval = 0xFF;
    static uint32_t loading_asset = PC_ASSET_NONE;
    static double loading_since = 0.0;
    if (loading_interval != ctx.view.interval || loading_asset != ctx.instrument.asset) {
        loading_interval = ctx.view.interval;
        loading_asset = ctx.instrument.asset;
        loading_since = ImGui::GetTime();
    }
    const bool venue_interval = ctx.view.interval >= PC_IV_FIRST_VENUE;
    if (venue_interval && n < kMinBars && ImGui::GetTime() - loading_since < kBackfillTimeoutS) {
        char text[64];
        std::snprintf(text, sizeof(text), "loading %s candles...", interval_label);
        draw_loading(text);
    } else if (n == 0 && venue_interval) {
        ImGui::TextDisabled("no candles yet for this timeframe");
    } else if (n == 0) {
        ImGui::TextDisabled(
            "%s candles are built from live trades (the venue serves none below "
            "1m) -- waiting for the first print.",
            interval_label);
    } else {
        Levels levels;
        collect_levels(ctx, levels);
        ChartInput in{};
        in.candles = g_candles;
        in.count = n;
        in.asset = ctx.instrument.asset;
        in.interval = ctx.view.interval;
        in.interval_ms = md::kIntervalMs[ctx.view.interval];
        in.now_ms = ctx.now_ms;
        in.sz_decimals = ctx.sz_decimals;
        in.symbol = lookup_asset(ctx.universe, ctx.instrument.asset).coin;
        in.interval_label = interval_label;
        in.levels = levels.items;
        in.level_count = levels.count;
        draw_chart_widget(chart, in);
    }
    ImGui::End();
}

}  // namespace pc::ui
