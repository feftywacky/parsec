#include "ui/widgets/number_fmt.hpp"

#include <algorithm>
#include <cstdio>
#include <ctime>
#include <limits>

namespace pc::ui {
namespace {

constexpr uint64_t kPow10[9] = {1, 10, 100, 1000, 10000, 100000, 1000000, 10000000, 100000000};

using ull = unsigned long long;

// The magnitude of `value`; well defined for INT64_MIN too.
uint64_t magnitude(int64_t value) noexcept {
    return value < 0 ? 0 - static_cast<uint64_t>(value) : static_cast<uint64_t>(value);
}

// Writes `value`'s digits, optionally with a comma every three, and returns the length.
size_t write_whole(uint64_t value, bool grouped, char* out) noexcept {
    char digits[24];
    const int n = std::snprintf(digits, sizeof(digits), "%llu", static_cast<ull>(value));
    size_t pos = 0;
    for (int i = 0; i < n; ++i) {
        if (grouped && i > 0 && (n - i) % 3 == 0)
            out[pos++] = ',';
        out[pos++] = digits[i];
    }
    out[pos] = '\0';
    return pos;
}

// `value` at `decimals` places, rounded to nearest with ties away from zero.
const char* format_scaled(int64_t value, int decimals, bool grouped, const char* prefix,
                          const char* suffix, char* out, size_t cap) noexcept {
    decimals = std::clamp(decimals, 0, 8);
    const uint64_t mag = magnitude(value);
    uint64_t whole = mag / static_cast<uint64_t>(kScale);
    const uint64_t divisor = kPow10[8 - decimals];
    uint64_t frac = (mag % static_cast<uint64_t>(kScale) + divisor / 2) / divisor;
    if (frac >= kPow10[decimals]) {  // the rounding carried into the whole part
        frac = 0;
        ++whole;
    }
    char body[40];
    write_whole(whole, grouped, body);
    const char* sign = value < 0 ? "-" : "";
    if (decimals > 0)
        std::snprintf(out, cap, "%s%s%s.%0*llu%s", sign, prefix, body, decimals,
                      static_cast<ull>(frac), suffix);
    else
        std::snprintf(out, cap, "%s%s%s%s", sign, prefix, body, suffix);
    return out;
}

}  // namespace

const char* format_px(Px value, uint8_t sz_decimals, char* out, size_t cap) noexcept {
    return format_scaled(value, 6 - std::min<int>(sz_decimals, 6), false, "", "", out, cap);
}

const char* format_px_decimals(Px value, int decimals, char* out, size_t cap) noexcept {
    return format_scaled(value, decimals, false, "", "", out, cap);
}

const char* format_qty(Qty value, uint8_t sz_decimals, char* out, size_t cap) noexcept {
    return format_scaled(value, sz_decimals, false, "", "", out, cap);
}

const char* format_usd(Usd value, char* out, size_t cap) noexcept {
    return format_scaled(value, 2, true, "$", "", out, cap);
}

const char* format_usd_fine(Usd value, char* out, size_t cap) noexcept {
    const uint64_t mag = magnitude(value);
    return format_scaled(value, mag != 0 && mag < static_cast<uint64_t>(kScale) ? 6 : 2, true, "$",
                         "", out, cap);
}

const char* format_pct(int64_t value_1e8, int decimals, char* out, size_t cap) noexcept {
    const __int128 pct = static_cast<__int128>(value_1e8) * 100;
    const auto clamped = static_cast<int64_t>(std::clamp<__int128>(
        pct, std::numeric_limits<int64_t>::min(), std::numeric_limits<int64_t>::max()));
    return format_scaled(clamped, decimals, false, "", "%", out, cap);
}

const char* format_count(int64_t value, char* out, size_t cap) noexcept {
    char body[40];
    write_whole(magnitude(value), true, body);
    std::snprintf(out, cap, "%s%s", value < 0 ? "-" : "", body);
    return out;
}

const char* format_duration(uint64_t ms, char* out, size_t cap) noexcept {
    const uint64_t total = ms / 1000;
    const struct {
        uint64_t count;
        char unit;
    } parts[] = {{total / 86400, 'd'},
                 {total % 86400 / 3600, 'h'},
                 {total % 3600 / 60, 'm'},
                 {total % 60, 's'}};
    for (size_t i = 0; i < 4; ++i) {
        if (parts[i].count == 0 && i < 3)
            continue;
        if (i < 3 && parts[i + 1].count != 0)
            std::snprintf(out, cap, "%llu%c %llu%c", static_cast<ull>(parts[i].count),
                          parts[i].unit, static_cast<ull>(parts[i + 1].count), parts[i + 1].unit);
        else
            std::snprintf(out, cap, "%llu%c", static_cast<ull>(parts[i].count), parts[i].unit);
        break;
    }
    return out;
}

const char* format_time_ms(uint64_t unix_ms, char* out, size_t cap) noexcept {
    const auto seconds = static_cast<std::time_t>(unix_ms / 1000);
    std::tm tm{};
    if (unix_ms == 0 || localtime_r(&seconds, &tm) == nullptr)
        std::snprintf(out, cap, "--");
    else
        std::snprintf(out, cap, "%d/%d/%d - %02d:%02d:%02d", tm.tm_mon + 1, tm.tm_mday,
                      tm.tm_year + 1900, tm.tm_hour, tm.tm_min, tm.tm_sec);
    return out;
}

bool parse_fixed(const char* text, int64_t* out) noexcept {
    if (text == nullptr)
        return false;
    constexpr int64_t kMaxWhole = std::numeric_limits<int64_t>::max() / kScale - 1;
    int64_t whole = 0, frac = 0;
    int frac_digits = 0;
    bool seen_dot = false, any_digit = false;
    for (const char* p = text; *p != '\0'; ++p) {
        if (*p == '.' && !seen_dot) {
            seen_dot = true;
            continue;
        }
        if (*p < '0' || *p > '9')
            return false;
        any_digit = true;
        if (!seen_dot) {
            whole = whole * 10 + (*p - '0');
            if (whole > kMaxWhole)
                return false;  // would not fit once scaled
        } else if (frac_digits < 8) {
            frac = frac * 10 + (*p - '0');
            ++frac_digits;
        }
    }
    if (!any_digit)
        return false;
    *out = whole * kScale + frac * static_cast<int64_t>(kPow10[8 - frac_digits]);
    return true;
}

}  // namespace pc::ui
