#include <doctest/doctest.h>

#include "md/candle_series.hpp"
#include "md/feed_clock.hpp"
#include "md/l2_book.hpp"
#include "md/market_store.hpp"
#include "parsec/parsec.h"

using namespace pc;
using namespace pc::md;

namespace {

pc_candle bar(uint64_t open_ms, Px close = 0, uint32_t trades = 0) {
    pc_candle c{};
    c.open_ms = open_ms;
    c.c = close;
    c.n = trades;
    c.interval = PC_IV_1M;
    return c;
}

pc_event market_event(uint16_t kind, uint32_t asset, uint16_t flags = 0) {
    pc_event e{};
    e.kind = kind;
    e.asset = asset;
    e.flags = flags;
    e.exch_time_ms = 1000;
    return e;
}

}  // namespace

TEST_CASE("L2Book::sweep reports the unfilled remainder when the book is too thin") {
    pc_l2 update{};
    update.n_ask = 1;
    update.asks[0] = {100 * kScale, 1 * kScale};
    L2Book book;
    book.apply(update, 12345, 2);
    CHECK(book.exch_time_ms() == 12345);

    const auto fill = book.sweep(Side::Buy, 3 * kScale);
    CHECK(fill.filled == 1 * kScale);
    CHECK(fill.unfilled == 2 * kScale);
}

TEST_CASE("CandleSeries::apply replaces a recent bar and drops one that is out of order") {
    CandleSeries series;
    series.apply(bar(1000, 1));
    series.apply(bar(2000, 2));
    series.apply(bar(3000, 3));
    // The stream can close out the previous bar just after the next one has opened.
    series.apply(bar(2000, 22));
    REQUIRE(series.size() == 3);
    CHECK(series.at(1).c == 22);
    CHECK(series.at(2).c == 3);
    // A bar from before anything held is not appended after newer ones.
    series.apply(bar(500, 9));
    REQUIRE(series.size() == 3);
    CHECK(series.at(0).open_ms == 1000);
    CHECK(series.at(2).open_ms == 3000);
}

TEST_CASE("CandleSeries::backfill merges history, and a tie keeps the bar already held") {
    CandleSeries series;
    series.apply(bar(300, 42));  // a live bar that arrived before the history did

    const pc_candle history[] = {bar(100), bar(200), bar(300, 999)};
    series.backfill(history, 3);

    REQUIRE(series.size() == 3);
    CHECK(series.at(0).open_ms == 100);
    CHECK(series.at(1).open_ms == 200);
    CHECK(series.at(2).open_ms == 300);
    CHECK(series.at(2).c == 42);
}

TEST_CASE("CandleSeries::backfill keeps whichever copy of a bar has seen more trades") {
    CandleSeries series;
    series.apply(bar(100, 1, 50));  // cut short by a disconnect
    series.apply(bar(200, 2, 80));  // still live, ahead of the snapshot
    const pc_candle history[] = {bar(100, 11, 70), bar(200, 22, 60)};
    series.backfill(history, 2);

    REQUIRE(series.size() == 2);
    CHECK(series.at(0).c == 11);  // the venue's completed bar replaces the partial one
    CHECK(series.at(1).c == 2);   // the live bar outranks the snapshot's older copy
}

TEST_CASE("CandleSeries::backfill fills the hole a disconnect leaves") {
    // The socket drops, the stream resumes at the present, and the live bar is appended
    // straight after the last one from before: a hole whose bars are all newer than the
    // oldest bar held. The re-fetch after reconnecting spans it.
    CandleSeries series;
    series.apply(bar(1000, 7));
    series.apply(bar(5000, 9));

    pc_candle refetch[5];
    for (uint64_t k = 0; k < 5; ++k)
        refetch[k] = bar(1000 * (k + 1), 999);
    series.backfill(refetch, 5);

    REQUIRE(series.size() == 5);
    for (uint64_t k = 0; k < 5; ++k)
        CHECK(series.at(k).open_ms == 1000 * (k + 1));
    CHECK(series.at(0).c == 7);
    CHECK(series.at(2).c == 999);
    CHECK(series.at(4).c == 9);
}

TEST_CASE("CandleSeries::clear starts the series over") {
    CandleSeries series;
    series.apply(bar(1000, 42));
    series.clear();
    CHECK(series.size() == 0);

    series.apply(bar(5000, 7));
    REQUIRE(series.size() == 1);
    CHECK(series.at(0).open_ms == 5000);
    pc_candle out[4]{};
    CHECK(series.copy_recent(out, 4) == 1);
    CHECK(out[0].c == 7);

    series.clear();
    const pc_candle refetch[] = {bar(2000), bar(3000), bar(4000)};
    series.backfill(refetch, 3);
    REQUIRE(series.size() == 3);
    CHECK(series.at(0).open_ms == 2000);
    CHECK(series.at(2).open_ms == 4000);
}

TEST_CASE("CandleSeries::copy_recent returns the newest window, oldest first") {
    CandleSeries series;
    for (uint64_t i = 0; i < 10; ++i)
        series.apply(bar(i, static_cast<Px>(i)));
    pc_candle out[4]{};
    REQUIRE(series.copy_recent(out, 4) == 4);
    CHECK(out[0].open_ms == 6);
    CHECK(out[3].open_ms == 9);
}

// The venue serves no candles below one minute, so those series are folded from prints.

TEST_CASE("CandleSeries::fold_trade builds OHLCV buckets from prints") {
    CandleSeries series;
    series.fold_trade(100 * kScale, 2 * kScale, 10'000, 1000, PC_IV_1S);
    series.fold_trade(105 * kScale, 1 * kScale, 10'400, 1000, PC_IV_1S);
    series.fold_trade(95 * kScale, 3 * kScale, 10'900, 1000, PC_IV_1S);

    REQUIRE(series.size() == 1);
    const pc_candle& b = series.at(0);
    CHECK(b.open_ms == 10'000);
    CHECK(b.close_ms == 10'999);
    CHECK(b.o == 100 * kScale);
    CHECK(b.h == 105 * kScale);
    CHECK(b.l == 95 * kScale);
    CHECK(b.c == 95 * kScale);
    CHECK(b.v == 6 * kScale);
    CHECK(b.n == 3);
    CHECK(b.interval == PC_IV_1S);
}

TEST_CASE("CandleSeries::fold_trade opens a bucket at each boundary and skips empty ones") {
    CandleSeries series;
    series.fold_trade(100 * kScale, 1 * kScale, 10'999, 1000, PC_IV_1S);
    series.fold_trade(101 * kScale, 1 * kScale, 11'000, 1000, PC_IV_1S);
    // Nothing trades for 34 seconds: no flat bars are invented for them.
    series.fold_trade(102 * kScale, 1 * kScale, 45'000, 1000, PC_IV_1S);
    // A late print for a bucket that has closed is ignored.
    series.fold_trade(999 * kScale, 1 * kScale, 11'500, 1000, PC_IV_1S);
    REQUIRE(series.size() == 3);
    CHECK(series.at(0).open_ms == 10'000);
    CHECK(series.at(1).open_ms == 11'000);
    CHECK(series.at(1).o == 101 * kScale);
    CHECK(series.at(1).h == 101 * kScale);
    CHECK(series.at(2).open_ms == 45'000);

    CandleSeries half_minute;
    half_minute.fold_trade(100 * kScale, 1 * kScale, 1'000'000, 30'000, PC_IV_30S);
    half_minute.fold_trade(101 * kScale, 1 * kScale, 1'019'999, 30'000, PC_IV_30S);
    REQUIRE(half_minute.size() == 1);
    CHECK(half_minute.at(0).open_ms == 990'000);
    CHECK(half_minute.at(0).c == 101 * kScale);
}

TEST_CASE("MarketStore ignores assets out of range and events that are not market data") {
    MarketStore store;
    CHECK(store.find(PC_ASSET_NONE) == nullptr);
    CHECK(store.find(MarketStore::kMaxAssets) == nullptr);
    store.apply(market_event(PC_EV_BBO, PC_ASSET_NONE), 1);

    // An account event names an asset the user may never look at: it must not allocate that
    // asset's market storage.
    store.apply(market_event(PC_EV_POSITION, 9), 1);
    store.apply(market_event(PC_EV_FILL, 9), 1);
    CHECK(store.find(9) == nullptr);

    InstrumentSnapshot snap{};
    CHECK_FALSE(store.snapshot(PC_ASSET_NONE, snap));
    CHECK_FALSE(store.snapshot(9, snap));
    CHECK_FALSE(snap.valid());
}

TEST_CASE("MarketStore allocates an asset on its first market data and snapshots it") {
    MarketStore store;
    pc_event ev = market_event(PC_EV_BBO, 7);
    ev.u.bbo.has_bid = ev.u.bbo.has_ask = 1;
    ev.u.bbo.bid = {100 * kScale, 1 * kScale};
    ev.u.bbo.ask = {101 * kScale, 1 * kScale};
    store.apply(ev, 5'000'000);

    REQUIRE(store.find(7) != nullptr);
    InstrumentSnapshot snap{};
    REQUIRE(store.snapshot(7, snap));
    CHECK(snap.asset == 7);
    CHECK(snap.bbo.execution_bid_px() == 100 * kScale);
    CHECK(snap.bbo.execution_ask_px() == 101 * kScale);
    CHECK(snap.book.best_bid() == 100 * kScale);  // the display book carries the touch
    CHECK(snap.clocks.bbo.seen());
    CHECK_FALSE(snap.clocks.book.seen());
    static_assert(sizeof(InstrumentSnapshot) <= 64 * 1024);
}

TEST_CASE("MarketStore folds prints into the sub-minute series only") {
    MarketStore store;
    pc_event ev = market_event(PC_EV_TRADE, 3);
    ev.u.trade.px = 100 * kScale;
    ev.u.trade.sz = 1 * kScale;
    ev.u.trade.time_ms = 61'000;
    store.apply(ev, 1);

    const AssetMarket* market = store.find(3);
    REQUIRE(market != nullptr);
    for (uint8_t iv = 0; iv < PC_IV_FIRST_VENUE; ++iv)
        CHECK(market->candles[iv].size() == 1);
    // A partial first bar here would later outrank the venue's real one.
    for (uint8_t iv = PC_IV_FIRST_VENUE; iv < kIntervalCount; ++iv)
        CHECK(market->candles[iv].size() == 0);
}

TEST_CASE("MarketStore merges a candle snapshot when its run ends, and reset forgets it") {
    MarketStore store;
    pc_event live = market_event(PC_EV_CANDLE, 3);
    live.u.candle = bar(180'000, 42, 5);
    store.apply(live, 1);

    const uint16_t flags[] = {PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN, PC_F_SNAPSHOT,
                              PC_F_SNAPSHOT | PC_F_SNAPSHOT_END};
    const CandleSeries& series = store.find(3)->candles[PC_IV_1M];
    for (uint64_t k = 0; k < 3; ++k) {
        CHECK(series.size() == 1);  // nothing lands until the run is complete
        pc_event ev = market_event(PC_EV_CANDLE, 3, flags[k]);
        ev.u.candle = bar(60'000 * (k + 1), 7, 1);
        store.apply(ev, 1);
    }
    REQUIRE(series.size() == 3);
    CHECK(series.at(0).open_ms == 60'000);
    CHECK(series.at(2).c == 42);  // the live bar has seen more trades than the snapshot's

    pc_event trade = market_event(PC_EV_TRADE, 3);
    trade.u.trade.px = 100 * kScale;
    trade.u.trade.sz = 1 * kScale;
    trade.u.trade.time_ms = 181'000;
    store.apply(trade, 1);
    pc_event book = market_event(PC_EV_L2_BOOK, 3);
    book.u.l2.n_bid = 1;
    book.u.l2.bids[0] = {99 * kScale, 1 * kScale};
    store.apply(book, 1);
    CHECK(store.find(3)->book.bid_count() == 1);

    store.reset_book(3);
    CHECK(store.find(3)->book.bid_count() == 0);
    CHECK(series.size() == 3);
    store.reset(3);
    CHECK(series.size() == 0);                            // would have a hole
    CHECK(store.find(3)->candles[PC_IV_1S].size() == 1);  // built locally: kept
}

TEST_CASE("FeedClock calls a feed quiet only well past its own usual gap") {
    constexpr uint64_t kMs = 1'000'000;
    FeedClock never;
    CHECK_FALSE(never.seen());
    CHECK(never.age_ms(60'000 * kMs) == 0);
    CHECK_FALSE(never.quiet(60'000 * kMs));

    FeedClock slow;  // one update a second
    for (uint64_t t = 1; t <= 5; ++t)
        slow.on_update(t * 1000 * kMs);
    CHECK(slow.seen());
    CHECK(slow.cadence_ms == 1000);
    CHECK(slow.age_ms(5'250 * kMs) == 250);
    CHECK_FALSE(slow.quiet(14'000 * kMs));  // 9 s of silence is under ten usual gaps
    CHECK(slow.quiet(16'000 * kMs));

    FeedClock fast;  // ten a second: the 5 s floor decides
    for (uint64_t t = 1; t <= 20; ++t)
        fast.on_update(t * 100 * kMs);
    CHECK(fast.cadence_ms == 100);
    CHECK_FALSE(fast.quiet(6'000 * kMs));
    CHECK(fast.quiet(8'000 * kMs));
}
