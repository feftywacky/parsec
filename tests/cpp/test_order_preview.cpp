#include <doctest/doctest.h>

#include "portfolio/order_preview.hpp"

using namespace pc;
using namespace pc::portfolio;

TEST_CASE("order preview reports initial margin and effective fee in fixed-point USDC") {
    const Usd value = 100 * kScale;
    CHECK(initial_margin(value, 10) == 10 * kScale);
    CHECK(fee_estimate(value, 45'000) == 4'500'000);    // 0.045% = $0.045 on $100
    CHECK(fee_estimate(value, -15'000) == -1'500'000);  // maker rebate
    CHECK(maintenance_rate_for_max_leverage(50) == kScale / 100);
}

TEST_CASE("order preview maintenance margin is sign-agnostic in the position's direction") {
    const Usd rate = kScale / 100;  // 1%, i.e. maintenance_rate_for_max_leverage(50)
    CHECK(maintenance_margin(100 * kScale, rate) == kScale);
    // A short's position_value arrives negative on some paths; the requirement is the same.
    CHECK(maintenance_margin(-100 * kScale, rate) == kScale);
    CHECK(maintenance_margin(0, rate) == 0);
    CHECK(maintenance_margin(100 * kScale, 0) == 0);
}

TEST_CASE("order preview liquidation estimate matches an isolated position's own margin") {
    // The positions panel's fallback when the venue has not published liquidationPx yet:
    // 5.6 units at 1.9491 on 10x isolated, i.e. $10.91 notional behind $1.09 of margin, on a
    // coin whose max leverage is 10 (maintenance rate 5%).
    const Px entry = 194'910'000;                   // 1.9491
    const Qty size = 5 * kScale + kScale * 6 / 10;  // 5.6
    const Usd position_value = notional(entry, size);
    const Usd rate = maintenance_rate_for_max_leverage(10);
    const Usd margin_used = initial_margin(position_value, 10);
    const Usd available = margin_used - maintenance_margin(position_value, rate);

    const Px liq = estimated_liquidation_price(entry, size, available, rate);
    // Within a cent of the ~1.847 the ticket previews for the same position.
    CHECK(liq > 184'000'000);
    CHECK(liq < 185'500'000);
    CHECK(liq < entry);  // a long is liquidated below its entry
}

TEST_CASE("order preview converts a USDC notional to base quantity") {
    CHECK(qty_from_notional(100 * kScale, 20 * kScale) == 5 * kScale);
    CHECK(qty_from_notional(0, 20 * kScale) == 0);
    CHECK(qty_from_notional(100 * kScale, 0) == 0);
}

TEST_CASE("order preview liquidation formula handles long and short positions") {
    const Px entry = 100 * kScale;
    const Qty one = kScale;
    const Usd margin_after_maintenance = 9 * kScale;
    const Usd maintenance = kScale / 100;  // 1%

    const Px long_liq =
        estimated_liquidation_price(entry, one, margin_after_maintenance, maintenance);
    const Px short_liq =
        estimated_liquidation_price(entry, -one, margin_after_maintenance, maintenance);

    // The exact integer result is deliberately retained; the bounds make the test readable
    // while allowing the fixed-point division order to change by a few 1e-8 units.
    CHECK(long_liq > 90 * kScale);
    CHECK(long_liq < 91 * kScale);
    CHECK(short_liq > 108 * kScale);
    CHECK(short_liq < 109 * kScale);
}

TEST_CASE("order preview refuses liquidation estimates without usable inputs") {
    CHECK(estimated_liquidation_price(100 * kScale, 0, 9 * kScale, kScale / 100) == 0);
    CHECK(estimated_liquidation_price(100 * kScale, kScale, 9 * kScale, -1) == 0);
    CHECK(estimated_liquidation_price(100 * kScale, kScale, -1, kScale / 100) == 0);
}

TEST_CASE("order preview scales a price move into return on posted margin") {
    // The ticket's headline case: a 10.666...% take-profit on a 10x long is a ~106.67% return
    // on the margin actually posted, not a 10.67% one.
    const int64_t ten_pct = kScale / 10;
    CHECK(roe_from_price_move(ten_pct, 10) == kScale);
    CHECK(roe_from_price_move(ten_pct, 1) == ten_pct);
    // Leverage 0 is "unknown", not "multiply by zero" -- returning 0 would print a levered
    // trade as having no return at all.
    CHECK(roe_from_price_move(ten_pct, 0) == ten_pct);
    // Signs are preserved, so a stop still reads as a negative return.
    CHECK(roe_from_price_move(-ten_pct, 10) == -kScale);
}

TEST_CASE("order preview flags a stop the venue liquidates through first") {
    const Px liq_long = 68'354 * kScale;
    const Px liq_short = 81'000 * kScale;
    const Qty long_sz = kScale;
    const Qty short_sz = -kScale;

    // A -15% stop on a 10x long from 75,000 lands at 63,750, well below liquidation.
    CHECK(stop_beyond_liquidation(63'750 * kScale, liq_long, long_sz));
    CHECK(stop_beyond_liquidation(liq_long, liq_long, long_sz));  // exactly at it still loses
    CHECK_FALSE(stop_beyond_liquidation(70'000 * kScale, liq_long, long_sz));

    // Mirrored for a short: the stop is above entry, and liquidation is above the stop.
    CHECK(stop_beyond_liquidation(85'000 * kScale, liq_short, short_sz));
    CHECK_FALSE(stop_beyond_liquidation(79'000 * kScale, liq_short, short_sz));

    // An unknown liquidation price is never reported as unsafe.
    CHECK_FALSE(stop_beyond_liquidation(63'750 * kScale, 0, long_sz));
    CHECK_FALSE(stop_beyond_liquidation(0, liq_long, long_sz));
    CHECK_FALSE(stop_beyond_liquidation(63'750 * kScale, liq_long, 0));
}

TEST_CASE("a size set on the slider follows the maximum when it changes") {
    // Half of what 40x allows, then the leverage is lowered to 5x: the venue's maximum shrinks
    // and the size has to shrink with it rather than stay four times too large.
    SizeIntent intent{SizeBy::Pct, 0, 0, 50};
    const Px price = 48'127 * kScale;
    const Qty max_at_40x = 518'900'000;  // 5.189 coins
    const Qty max_at_5x = 64'866'000;    // 0.64866 coins
    CHECK(resolve_size(intent, price, max_at_40x) == 259'450'000);
    CHECK(resolve_size(intent, price, max_at_5x) == 32'433'000);
    CHECK(resolve_size(intent, price, 0) == 0);  // this side cannot open at all
    intent.pct = 100;
    CHECK(resolve_size(intent, price, max_at_5x) == max_at_5x);
    intent.pct = 250;  // never past the maximum
    CHECK(resolve_size(intent, price, max_at_5x) == max_at_5x);
}

TEST_CASE("a size typed in USDC keeps its value when the price changes") {
    const SizeIntent intent{SizeBy::Usd, 0, 10'000 * kScale, 0};
    const Qty at_50k = resolve_size(intent, 50'000 * kScale, 0);
    const Qty at_40k = resolve_size(intent, 40'000 * kScale, 0);
    CHECK(at_50k == kScale / 5);  // 0.2 coins
    CHECK(at_40k == kScale / 4);  // 0.25 coins
    CHECK(notional(50'000 * kScale, at_50k) == 10'000 * kScale);
    CHECK(notional(40'000 * kScale, at_40k) == 10'000 * kScale);
    CHECK(resolve_size(intent, 0, 0) == 0);  // no price yet
}

TEST_CASE("a size typed in coins stays put, and the slider reports its true share") {
    const SizeIntent intent{SizeBy::Coins, 259'450'000, 0, 0};
    CHECK(resolve_size(intent, 48'127 * kScale, 64'866'000) == 259'450'000);
    CHECK(pct_of_max(259'450'000, 518'900'000) == 50);
    CHECK(pct_of_max(259'450'000, 64'866'000) == 100);  // over the maximum reads as full
    CHECK(pct_of_max(0, 64'866'000) == 0);
    CHECK(pct_of_max(259'450'000, 0) == 0);
}
