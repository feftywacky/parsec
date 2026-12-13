#pragma once
// Market data per asset, owned by the engine thread. An asset's storage (about 3.5 MB, mostly
// candle history) is allocated the first time market data arrives for it and never moves, so
// the UI thread may hold a pointer to it and read the candle and trade rings directly.
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <type_traits>
#include <vector>

#include "md/asset_ctx.hpp"
#include "md/bbo.hpp"
#include "md/candle_series.hpp"
#include "md/feed_clock.hpp"
#include "md/l2_book.hpp"
#include "md/trade_tape.hpp"
#include "parsec/parsec.h"

namespace pc::md {

inline constexpr uint8_t kIntervalCount = PC_IV_COUNT;
inline constexpr uint64_t kIntervalMs[kIntervalCount] = {
    1'000,       5'000,           10'000,           30'000,       // folded from trades
    60'000,      5 * 60'000,      15 * 60'000,      30 * 60'000,  // from here up: venue candles
    60 * 60'000, 4 * 60 * 60'000, 24 * 60 * 60'000,
};

struct AssetMarket {
    L2Book book{};
    Bbo bbo{};
    TradeTape trades{};
    std::array<CandleSeries, kIntervalCount> candles{};
    AssetCtx ctx{};
    FeedClocks clocks{};
};

// What the UI needs every frame for the selected asset; small enough to copy.
struct InstrumentSnapshot {
    uint32_t asset{PC_ASSET_NONE};
    L2Book book{};  // the display book: see md/book_merge.hpp
    Bbo bbo{};
    AssetCtx ctx{};
    FeedClocks clocks{};

    [[nodiscard]] bool valid() const noexcept { return asset != PC_ASSET_NONE; }
};
static_assert(std::is_trivially_copyable_v<InstrumentSnapshot>);

class MarketStore {
public:
    static constexpr size_t kMaxAssets = 512;

    // Applies a market-data event; every other kind is ignored. `now_ns` is the local
    // monotonic time it was received.
    void apply(const pc_event& event, uint64_t now_ns) noexcept;
    // Null until market data has arrived for `asset`. Safe from any thread.
    [[nodiscard]] const AssetMarket* find(uint32_t asset) const noexcept;
    bool snapshot(uint32_t asset, InstrumentSnapshot& out) const noexcept;
    // Forgets the book of an asset whose book subscription changed or ended, so the next
    // snapshot starts from the venue's and not from a stale ladder.
    void reset_book(uint32_t asset) noexcept;
    // Also forgets its venue candles: they would have a hole after a resubscribe.
    void reset(uint32_t asset) noexcept;

private:
    AssetMarket* find_mut(uint32_t asset) noexcept;

    std::vector<pc_candle> staged_{};  // the candle snapshot run being received
    std::array<std::unique_ptr<AssetMarket>, kMaxAssets> owners_{};
    std::array<std::atomic<AssetMarket*>, kMaxAssets> slots_{};
};

}  // namespace pc::md
