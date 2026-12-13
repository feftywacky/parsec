#pragma once
// Axis arithmetic for the chart: where price gridlines land, which bars get a time label, and
// the price-to-pixel mapping. Free of ImGui so it can be tested on its own.
#include <cstddef>
#include <cstdint>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::ui {

// Where `price` sits between `lo` (0.0) and `hi` (1.0), linearly or on a log axis, and the
// inverse. Everything that places a price goes through these, so a label cannot land on a
// different pixel from its gridline.
[[nodiscard]] double price_frac(double price, double lo, double hi, bool log_scale) noexcept;
[[nodiscard]] double frac_price(double frac, double lo, double hi, bool log_scale) noexcept;

// Gridline prices, in fixed point so every label is exact.
struct PriceTicks {
    static constexpr int kMax = 40;
    Px values[kMax]{};
    int count{};
    int decimals{};  // what the chosen step needs, and so what every label prints at
};

// Round-number gridlines (1, 2, 2.5, 5 x 10^k) inside [lo, hi], at least `min_gap_px` apart on
// an axis `height_px` tall, and never finer than `max_decimals`, the venue's price precision.
[[nodiscard]] PriceTicks price_ticks(double lo, double hi, float height_px, float min_gap_px,
                                     bool log_scale, int max_decimals) noexcept;

// The largest calendar boundary a bar opens on. Heavier ticks are placed first, so a day
// boundary survives the thinning that drops the hours around it.
enum class TimeTickWeight : uint8_t { Minor = 0, Day, Week, Month, Year };

struct TimeTick {
    size_t index{};  // the bar it sits on
    TimeTickWeight weight{};
    char label[12]{};
};

struct TimeTicks {
    static constexpr int kMax = 64;
    TimeTick ticks[kMax]{};
    int count{};
};

// Labels for the bars in [first, last], no two closer than `min_gap_px` at `bar_spacing`.
// Chosen per bar, not per unit of time, so a gap in the series collapses on the axis too.
[[nodiscard]] TimeTicks time_ticks(const pc_candle* candles, size_t first, size_t last,
                                   uint64_t interval_ms, float bar_spacing,
                                   float min_gap_px) noexcept;

// The crosshair's time readout in UTC, as precise as the timeframe warrants.
const char* format_bar_time(uint64_t open_ms, uint64_t interval_ms, char* out, size_t cap) noexcept;

// Seconds left in the bar that opened at `open_ms`; 0 once it has closed.
[[nodiscard]] uint64_t bar_seconds_left(uint64_t open_ms, uint64_t interval_ms,
                                        uint64_t now_ms) noexcept;

}  // namespace pc::ui
