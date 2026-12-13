#pragma once
// The chart: a candlestick pane with its own price and time axes, drawn with ImDrawList.
//
// The view is indexed by bar, not by time: every bar is the same width, zoom is pixels per
// bar, and a gap in the series (an outage, an unsubscribed stretch) collapses instead of
// opening a hole.
#include <imgui.h>

#include <cstddef>
#include <cstdint>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::ui {

enum class ChartStyle : uint8_t { Candles = 0, Hollow, Bars, Line, Area, kCount };
const char* chart_style_label(ChartStyle style) noexcept;

// The ruler: drag out a box and read what the move was worth. It outlives the drag that made
// it, so it can be read afterwards.
struct ChartMeasure {
    bool armed{};     // the toolbar button: the next click measures instead of panning
    bool dragging{};  // the far corner is following the cursor
    bool shown{};
    // Bar indices; they may lie past the newest bar, to measure into the empty pane.
    long from_index{}, to_index{};
    Px from_price{}, to_price{};
};

// What the view remembers between frames.
struct ChartState {
    float bar_spacing{8.0F};  // zoom, in pixels per bar
    // Pan, in bars of empty pane past the newest bar. Measured from the newest bar so the
    // chart follows a live market without doing anything.
    double right_offset{6.0};
    bool auto_price{true};  // the price axis re-fits the visible bars every frame
    bool log_price{};
    double price_lo{0.0}, price_hi{1.0};  // the axis range; authoritative while !auto_price
    ChartStyle style{ChartStyle::Candles};
    bool show_volume{true};
    ChartMeasure measure{};

    // Bookkeeping owned by the widget.
    uint32_t framed_asset{PC_ASSET_NONE};
    uint8_t framed_interval{0xFF};
    bool framed{};
    uint64_t last_open_ms{};  // the newest bar last frame
    bool last_bar_visible{true};
    double drag_price_lo{}, drag_price_hi{};  // the axis range when a drag began
    float drag_bar_spacing{};
    double scroll_from{}, scroll_to{}, scroll_t0{-1.0};  // the jump-to-live animation
};

// A labelled horizontal price line: a dashed rule across the pane, a name chip at its right
// end and a price tag in the axis gutter. Entry, liquidation and resting orders all use it.
struct ChartLevel {
    Px price{};
    char label[32]{};  // "LIQ EST", "BUY 0.10": the name, never the price
    ImVec4 color{};
    float thickness{1.0F};
    int rank{};  // who keeps their gutter tag when two collide; higher wins
};

struct ChartInput {
    const pc_candle* candles{};  // oldest first
    size_t count{};
    // The series' identity, so the view re-frames for a new instrument or timeframe only.
    uint32_t asset{};
    uint8_t interval{};
    uint64_t interval_ms{};
    uint64_t now_ms{};
    uint8_t sz_decimals{};
    const char* symbol{};
    const char* interval_label{};
    const ChartLevel* levels{};
    size_t level_count{};
};

// Draws the chart into the rest of the current window and applies this frame's mouse input.
void draw_chart_widget(ChartState& state, const ChartInput& in);
// Default zoom, back at the live edge, auto price.
void reset_chart_view(ChartState& state) noexcept;

}  // namespace pc::ui
