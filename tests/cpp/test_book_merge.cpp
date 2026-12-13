// md::merge_display_book lays the fast bbo feed over the slower 20-level ladder. The cases
// that matter are the ones where the ladder is wrong rather than merely late: a level the
// market has since traded through must not be shown.
#include <doctest/doctest.h>

#include "md/bbo.hpp"
#include "md/book_merge.hpp"
#include "md/l2_book.hpp"

using namespace pc;
using namespace pc::md;

namespace {

pc_level lvl(double px, double sz) {
    return {static_cast<Px>(px * static_cast<double>(kScale)),
            static_cast<Qty>(sz * static_cast<double>(kScale))};
}

// A ladder of one-unit levels: bids descending and asks ascending from the given touches.
L2Book make_book(double bid_top, double ask_top, uint8_t levels, uint64_t exch_ms,
                 double step = 1.0) {
    pc_l2 l2{};
    for (uint8_t i = 0; i < levels; ++i) {
        l2.bids[i] = lvl(bid_top - i * step, 1.0);
        l2.asks[i] = lvl(ask_top + i * step, 1.0);
    }
    l2.n_bid = l2.n_ask = levels;
    L2Book book;
    book.apply(l2, exch_ms, exch_ms * 1'000'000);
    return book;
}

// A two-unit touch on each side.
Bbo make_bbo(double bid, double ask, uint64_t exch_ms) {
    pc_bbo b{};
    b.bid = lvl(bid, 2.0);
    b.ask = lvl(ask, 2.0);
    b.has_bid = b.has_ask = 1;
    Bbo bbo;
    bbo.apply(b, exch_ms, exch_ms * 1'000'000);
    return bbo;
}

double px_of(const pc_level& l) {
    return static_cast<double>(l.px) / static_cast<double>(kScale);
}

L2Book merged(const L2Book& book, const Bbo& bbo) {
    L2Book out;
    merge_display_book(book, bbo, out);
    return out;
}

}  // namespace

TEST_CASE("the bbo's touch replaces the ladder's top level") {
    const L2Book book = make_book(100.0, 101.0, 20, 1000);
    const Bbo bbo = make_bbo(100.0, 101.0, 1500);
    const L2Book out = merged(book, bbo);

    CHECK(out.bid_count() == 20);
    CHECK(out.ask_count() == 20);
    CHECK(px_of(out.bids()[0]) == doctest::Approx(100.0));
    CHECK(out.bids()[0].sz == bbo.execution_bid_sz());  // the fresher size, not the ladder's
    CHECK(out.bids()[0].sz != book.bids()[0].sz);
    for (uint8_t i = 1; i < out.bid_count(); ++i)
        CHECK(out.bids()[i].px < out.bids()[i - 1].px);
    for (uint8_t i = 1; i < out.ask_count(); ++i)
        CHECK(out.asks()[i].px > out.asks()[i - 1].px);
    CHECK(out.exch_time_ms() == 1500);  // stamped with the freshest source
}

TEST_CASE("levels the market has traded through are dropped") {
    // The ladder still shows bids up to 100; the bbo says the market is now 97 / 98.
    const L2Book out = merged(make_book(100.0, 101.0, 20, 1000), make_bbo(97.0, 98.0, 1500));

    CHECK(px_of(out.bids()[0]) == doctest::Approx(97.0));
    for (uint8_t i = 0; i < out.bid_count(); ++i)
        CHECK(px_of(out.bids()[i]) <= 97.0);
    CHECK(px_of(out.asks()[0]) == doctest::Approx(98.0));
    CHECK(out.best_bid() < out.best_ask());
}

TEST_CASE("a bbo older than the ladder, or none at all, leaves the ladder as it is") {
    const L2Book book = make_book(100.0, 101.0, 20, 5000);
    for (const Bbo& bbo : {make_bbo(97.0, 98.0, 1000), Bbo{}}) {
        const L2Book out = merged(book, bbo);
        CHECK(out.bid_count() == 20);
        CHECK(px_of(out.bids()[0]) == doctest::Approx(100.0));
        CHECK(out.bids()[0].sz == book.bids()[0].sz);
        CHECK(px_of(out.bids()[19]) == doctest::Approx(81.0));
        CHECK(out.exch_time_ms() == 5000);
    }
}

TEST_CASE("the bbo alone makes a one-level book") {
    const L2Book out = merged(L2Book{}, make_bbo(100.0, 101.0, 1500));
    CHECK(out.bid_count() == 1);
    CHECK(out.ask_count() == 1);
    CHECK(out.best_bid() < out.best_ask());
}

TEST_CASE("the merged book is never crossed") {
    // The bbo's bid is 102 while the ladder's asks still start at 101.
    const L2Book out = merged(make_book(100.0, 101.0, 20, 1000), make_bbo(102.0, 103.0, 1500));
    REQUIRE(out.bid_count() > 0);
    REQUIRE(out.ask_count() > 0);
    CHECK(px_of(out.bids()[0]) == doctest::Approx(102.0));
    CHECK(px_of(out.asks()[0]) == doctest::Approx(103.0));
    CHECK(out.best_bid() < out.best_ask());
}

// An aggregated ladder sits on a coarse grid ($10 here) while the bbo reports the native
// touch. The merged ladder stays on the grid, and a bucket keeps its own size: the bbo's size
// describes one price level, not the bucket.

TEST_CASE("an off-grid touch is filed under its bucket of an aggregated ladder") {
    const L2Book book = make_book(78580.0, 78590.0, 20, 1000, 10.0);
    const L2Book out = merged(book, make_bbo(78585.0, 78587.0, 1500));

    CHECK(px_of(out.bids()[0]) == doctest::Approx(78580.0));
    CHECK(out.bids()[0].sz == book.bids()[0].sz);
    CHECK(px_of(out.asks()[0]) == doctest::Approx(78590.0));
    CHECK(out.asks()[0].sz == book.asks()[0].sz);
    CHECK(out.bid_count() == 20);
    for (uint8_t i = 0; i < out.bid_count(); ++i)
        CHECK(out.bids()[i].px % (10 * kScale) == 0);
}

TEST_CASE("an aggregated ladder still drops the buckets the touch has passed") {
    // The ladder shows bids up to 78580; the market is now 78545 / 78555.
    const L2Book out =
        merged(make_book(78580.0, 78590.0, 20, 1000, 10.0), make_bbo(78545.0, 78555.0, 1500));

    CHECK(px_of(out.bids()[0]) == doctest::Approx(78540.0));  // 78545 rounds down for a bid
    for (uint8_t i = 0; i < out.bid_count(); ++i)
        CHECK(px_of(out.bids()[i]) <= 78540.0);
    CHECK(px_of(out.asks()[0]) == doctest::Approx(78560.0));  // 78555 rounds up for an ask
    CHECK(out.best_bid() < out.best_ask());
}
