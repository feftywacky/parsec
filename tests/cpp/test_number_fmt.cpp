#include <doctest/doctest.h>

#include <cstdint>
#include <cstring>
#include <limits>

#include "core/units.hpp"

// The formatter needs no ImGui, and the test binary does not link the UI library, so its
// implementation is compiled straight into this file.
#include "ui/widgets/number_fmt.cpp"

using namespace pc;
using namespace pc::ui;

namespace {
// Small helper so assertions read as string comparisons rather than char* pointer noise.
bool eq(const char* a, const char* b) {
    return std::strcmp(a, b) == 0;
}
}  // namespace

TEST_CASE("format_px renders at 6 - szDecimals decimal places") {
    char buf[64];
    // szDecimals 0 -> 6 price decimals.
    CHECK(eq(format_px(11834250000000LL, 0, buf, sizeof(buf)), "118342.500000"));
    // szDecimals 5 -> 1 price decimal (BTC-style perp with 5 sig fig sizing).
    CHECK(eq(format_px(11834250000000LL, 5, buf, sizeof(buf)), "118342.5"));
    // szDecimals 6 -> 0 price decimals (integer price only).
    CHECK(eq(format_px(11834250000000LL, 6, buf, sizeof(buf)), "118343"));  // rounds .5 up
    // szDecimals clamped above 6 behaves the same as 6.
    CHECK(eq(format_px(11834250000000LL, 8, buf, sizeof(buf)), "118343"));
}

TEST_CASE("format_qty renders at exactly szDecimals decimal places") {
    char buf[64];
    for (uint8_t sz = 0; sz <= 6; ++sz) {
        // 1.23456789 scaled by 1e8.
        format_qty(123456789LL, sz, buf, sizeof(buf));
        // Decimal point present iff sz > 0, and the string length matches sz decimals exactly.
        const char* dot = std::strchr(buf, '.');
        if (sz == 0) {
            CHECK(dot == nullptr);
        } else {
            REQUIRE(dot != nullptr);
            CHECK(std::strlen(dot + 1) == sz);
        }
    }
    CHECK(eq(format_qty(123000000LL, 0, buf, sizeof(buf)), "1"));
    CHECK(eq(format_qty(123000000LL, 2, buf, sizeof(buf)), "1.23"));
    CHECK(eq(format_qty(123456789LL, 6, buf, sizeof(buf)), "1.234568"));  // rounds last digit
}

TEST_CASE("format_qty handles szDecimals 0 through 6 boundary values exactly") {
    char buf[64];
    CHECK(eq(format_qty(kScale, 0, buf, sizeof(buf)), "1"));
    CHECK(eq(format_qty(kScale, 1, buf, sizeof(buf)), "1.0"));
    CHECK(eq(format_qty(kScale, 6, buf, sizeof(buf)), "1.000000"));
    // Smallest representable unit at szDecimals 6 is 1e-6, i.e. raw value 100 (100 * 1e-8).
    CHECK(eq(format_qty(100LL, 6, buf, sizeof(buf)), "0.000001"));
    // A raw value below that unit (here 1, i.e. 1e-8) rounds down to zero at 6 decimals.
    CHECK(eq(format_qty(1LL, 6, buf, sizeof(buf)), "0.000000"));
}

TEST_CASE("negatives") {
    char buf[64];
    CHECK(eq(format_px(-11834250000000LL, 5, buf, sizeof(buf)), "-118342.5"));
    CHECK(eq(format_qty(-123000000LL, 2, buf, sizeof(buf)), "-1.23"));
    CHECK(eq(format_usd(-123456LL, buf, sizeof(buf)), "-$0.00"));  // sub-cent negative rounds to 0
    CHECK(eq(format_usd(-100000000LL, buf, sizeof(buf)), "-$1.00"));
}

TEST_CASE("zero") {
    char buf[64];
    CHECK(eq(format_px(0, 0, buf, sizeof(buf)), "0.000000"));
    CHECK(eq(format_qty(0, 4, buf, sizeof(buf)), "0.0000"));
    CHECK(eq(format_usd(0, buf, sizeof(buf)), "$0.00"));
    CHECK(eq(format_pct(0, 2, buf, sizeof(buf)), "0.00%"));
}

TEST_CASE("sub-cent values round rather than truncate to nothing") {
    char buf[64];
    // $0.004 rounds to $0.00; $0.005 rounds to $0.01 (round-half-up on the magnitude).
    CHECK(eq(format_usd(400000LL, buf, sizeof(buf)), "$0.00"));
    CHECK(eq(format_usd(500000LL, buf, sizeof(buf)), "$0.01"));
    CHECK(eq(format_usd(1LL, buf, sizeof(buf)), "$0.00"));  // 1e-8 dollars, far below display
}

TEST_CASE("format_usd inserts thousands separators") {
    char buf[64];
    CHECK(eq(format_usd(kScale, buf, sizeof(buf)), "$1.00"));
    CHECK(eq(format_usd(1000LL * kScale, buf, sizeof(buf)), "$1,000.00"));
    CHECK(eq(format_usd(1234567LL * kScale, buf, sizeof(buf)), "$1,234,567.00"));
    CHECK(eq(format_usd(999LL * kScale, buf, sizeof(buf)), "$999.00"));  // no spurious comma
    CHECK(eq(format_usd(-1234567LL * kScale, buf, sizeof(buf)), "-$1,234,567.00"));
}

TEST_CASE("format_pct scales a 1e8 fraction to a percentage") {
    char buf[64];
    // 0.000125 (1e8-scaled: 12500) is 0.0125%.
    CHECK(eq(format_pct(12500LL, 4, buf, sizeof(buf)), "0.0125%"));
    // 1.0 (fully scaled, i.e. 100%) -> 100.00%.
    CHECK(eq(format_pct(kScale, 2, buf, sizeof(buf)), "100.00%"));
    CHECK(eq(format_pct(-kScale / 20, 2, buf, sizeof(buf)), "-5.00%"));  // -0.05 -> -5%
}

TEST_CASE("the largest and smallest int64 values do not overflow or corrupt the buffer") {
    char buf[64];
    const char* max_str = format_px(std::numeric_limits<int64_t>::max(), 0, buf, sizeof(buf));
    CHECK(max_str == buf);
    CHECK(buf[0] != '\0');
    CHECK(std::strlen(buf) < sizeof(buf));

    const char* min_str = format_px(std::numeric_limits<int64_t>::min(), 0, buf, sizeof(buf));
    CHECK(min_str[0] == '-');
    CHECK(std::strlen(buf) < sizeof(buf));

    // INT64_MIN is the one value whose negation overflows int64 -- exercise it at every
    // formatter to make sure none of them hit the UB `-value` shortcut.
    format_qty(std::numeric_limits<int64_t>::min(), 6, buf, sizeof(buf));
    CHECK(buf[0] == '-');
    format_usd(std::numeric_limits<int64_t>::min(), buf, sizeof(buf));
    CHECK(buf[0] == '-');
}

TEST_CASE("a too-small buffer truncates safely instead of overflowing") {
    char buf[4];
    format_usd(1234567LL * kScale, buf, sizeof(buf));
    CHECK(std::strlen(buf) == 3);  // cap - 1
    // No crash / ASan violation is the actual assertion here; the content is secondary.
}

TEST_CASE("format_px never shows more decimals than the venue's price precision allows") {
    char buf[64];
    for (uint8_t sz = 0; sz <= 6; ++sz) {
        format_px(123456789LL, sz, buf, sizeof(buf));
        const char* dot = std::strchr(buf, '.');
        const int expected_decimals = 6 - sz;
        if (expected_decimals == 0) {
            CHECK(dot == nullptr);
        } else {
            REQUIRE(dot != nullptr);
            CHECK(static_cast<int>(std::strlen(dot + 1)) == expected_decimals);
        }
    }
}

TEST_CASE("format_usd_fine keeps sub-cent amounts visible") {
    char buf[48];
    // The reported case: a 0.045% taker fee on a $10.91 order is ~$0.0049, which format_usd
    // renders as "$0.00" -- indistinguishable from no fee at all.
    CHECK(std::string(format_usd(490'000, buf, sizeof(buf))) == "$0.00");
    CHECK(std::string(format_usd_fine(490'000, buf, sizeof(buf))) == "$0.004900");
    CHECK(std::string(format_usd_fine(-490'000, buf, sizeof(buf))) == "-$0.004900");
    // At a dollar and above it stays the familiar two-decimal, grouped form.
    CHECK(std::string(format_usd_fine(1234 * kScale + kScale / 2, buf, sizeof(buf))) ==
          "$1,234.50");
    CHECK(std::string(format_usd_fine(0, buf, sizeof(buf))) == "$0.00");
}

TEST_CASE("format_count groups a plain integer") {
    char buf[64];
    CHECK(eq(format_count(0, buf, sizeof(buf)), "0"));
    CHECK(eq(format_count(999, buf, sizeof(buf)), "999"));
    CHECK(eq(format_count(1000, buf, sizeof(buf)), "1,000"));
    CHECK(eq(format_count(-1234567, buf, sizeof(buf)), "-1,234,567"));
    CHECK(eq(format_count(2262, buf, sizeof(buf)), "2,262"));
    // INT64_MIN has no positive counterpart; negating it directly is UB.
    CHECK(eq(format_count(std::numeric_limits<int64_t>::min(), buf, sizeof(buf)),
             "-9,223,372,036,854,775,808"));
    // Truncates rather than overflowing a short buffer.
    char small[4];
    format_count(1234567, small, sizeof(small));
    CHECK(std::strlen(small) == 3);
}

TEST_CASE("format_duration keeps two components at most") {
    char buf[32];
    CHECK(eq(format_duration(0, buf, sizeof(buf)), "0s"));
    CHECK(eq(format_duration(45'000, buf, sizeof(buf)), "45s"));
    CHECK(eq(format_duration(45 * 60'000, buf, sizeof(buf)), "45m"));
    CHECK(eq(format_duration(45 * 60'000 + 30'000, buf, sizeof(buf)), "45m 30s"));
    CHECK(eq(format_duration(6 * 3'600'000 + 45 * 60'000, buf, sizeof(buf)), "6h 45m"));
    // A whole number of hours drops the empty minutes rather than printing "6h 0m".
    CHECK(eq(format_duration(6 * 3'600'000, buf, sizeof(buf)), "6h"));
    CHECK(eq(format_duration(3 * 86'400'000 + 4 * 3'600'000, buf, sizeof(buf)), "3d 4h"));
    CHECK(eq(format_duration(3 * 86'400'000, buf, sizeof(buf)), "3d"));
    // Seconds are the finest component: sub-second spans read as 0s, not as an empty string.
    CHECK(eq(format_duration(500, buf, sizeof(buf)), "0s"));
}

TEST_CASE("parse_fixed reads plain decimals onto the 1e8 grid") {
    int64_t v = -1;
    CHECK(parse_fixed("0", &v));
    CHECK(v == 0);
    CHECK(parse_fixed("78123.5", &v));
    CHECK(v == 78123 * kScale + kScale / 2);
    CHECK(parse_fixed(".25", &v));
    CHECK(v == kScale / 4);
    CHECK(parse_fixed("1.", &v));
    CHECK(v == kScale);
    CHECK(parse_fixed("0.123456789", &v));  // digits past the eighth are dropped
    CHECK(v == 12345678);

    v = 7;
    for (const char* bad : {"", ".", "-1", "1e5", "1,000", "1.2.3", " 1", "$5"}) {
        CHECK_FALSE(parse_fixed(bad, &v));
        CHECK(v == 7);  // left alone on failure
    }
    CHECK_FALSE(parse_fixed(nullptr, &v));
}

TEST_CASE("parse_fixed rejects a number too large to scale instead of wrapping") {
    int64_t v = 7;
    CHECK(parse_fixed("92233720367", &v));
    CHECK(v == 92233720367LL * kScale);
    v = 7;
    CHECK_FALSE(parse_fixed("92233720368", &v));
    CHECK_FALSE(parse_fixed("99999999999999999999999999", &v));
    CHECK(v == 7);
}
