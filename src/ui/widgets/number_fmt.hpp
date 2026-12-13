#pragma once
// Text for fixed-point prices, sizes and amounts (int64 at 1e8). Everything is formatted with
// integer arithmetic only, so what is shown can never disagree with the value in its last
// digits the way a round trip through double can.
//
// Each function writes a NUL-terminated string into `out`, truncating to fit `cap`, and
// returns `out`.
#include <cstddef>
#include <cstdint>

#include "core/units.hpp"

namespace pc::ui {

// A price at the venue's precision for the asset: 6 - szDecimals decimal places.
const char* format_px(Px value, uint8_t sz_decimals, char* out, size_t cap) noexcept;
// A price at exactly `decimals` places, for axis labels spaced by a chosen step.
const char* format_px_decimals(Px value, int decimals, char* out, size_t cap) noexcept;
const char* format_qty(Qty value, uint8_t sz_decimals, char* out, size_t cap) noexcept;
// "$1,234.56", with the sign before the '$'.
const char* format_usd(Usd value, char* out, size_t cap) noexcept;
// As format_usd, but amounts under a dollar get 6 decimals: a fee of half a cent should not
// read as "$0.00".
const char* format_usd_fine(Usd value, char* out, size_t cap) noexcept;
// A 1e8-scaled fraction as a percentage: 12500 at 4 decimals is "0.0125%".
const char* format_pct(int64_t value_1e8, int decimals, char* out, size_t cap) noexcept;
// An integer with thousands separators.
const char* format_count(int64_t value, char* out, size_t cap) noexcept;
// At most two components, largest first: "6h 45m", "3d", "12s".
const char* format_duration(uint64_t ms, char* out, size_t cap) noexcept;
// "M/D/YYYY - HH:MM:SS" in local time, or "--" for 0.
const char* format_time_ms(uint64_t unix_ms, char* out, size_t cap) noexcept;

// Parses a plain non-negative decimal such as "118342.5". False, leaving *out alone, for
// anything else or a value too large to represent: a typo must never become a zero or a
// wrapped number in a price or size field. Digits past the 8th decimal are dropped.
[[nodiscard]] bool parse_fixed(const char* text, int64_t* out) noexcept;

}  // namespace pc::ui
