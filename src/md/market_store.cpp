#include "md/market_store.hpp"

#include "md/book_merge.hpp"

namespace pc::md {

const AssetMarket* MarketStore::find(uint32_t asset) const noexcept {
    return asset < kMaxAssets ? slots_[asset].load(std::memory_order_acquire) : nullptr;
}

AssetMarket* MarketStore::find_mut(uint32_t asset) noexcept {
    return asset < kMaxAssets ? slots_[asset].load(std::memory_order_acquire) : nullptr;
}

void MarketStore::apply(const pc_event& e, uint64_t now_ns) noexcept {
    // Only market data may allocate an asset's storage: account events name every asset the
    // account ever touched, and each allocation is megabytes.
    if (e.asset >= kMaxAssets || e.kind < PC_EV_L2_BOOK || e.kind > PC_EV_ASSET_CTX)
        return;
    auto& owner = owners_[e.asset];
    if (!owner) {
        owner = std::make_unique<AssetMarket>();
        slots_[e.asset].store(owner.get(), std::memory_order_release);
    }
    AssetMarket& a = *owner;
    switch (e.kind) {
        case PC_EV_L2_BOOK:
            a.book.apply(e.u.l2, e.exch_time_ms, e.recv_time_ns);
            a.clocks.book.on_update(now_ns);
            break;
        case PC_EV_BBO:
            a.bbo.apply(e.u.bbo, e.exch_time_ms, e.recv_time_ns);
            a.clocks.bbo.on_update(now_ns);
            break;
        case PC_EV_ASSET_CTX:
            a.ctx.apply(e.u.asset_ctx, e.exch_time_ms, e.recv_time_ns);
            a.clocks.ctx.on_update(now_ns);
            break;
        case PC_EV_TRADE:
            a.trades.apply(e.u.trade);
            // Only the sub-minute series are built from prints. Folding into the venue's own
            // intervals would leave a partial first bar that later outranks the real one.
            for (uint8_t iv = 0; iv < PC_IV_FIRST_VENUE; ++iv)
                a.candles[iv].fold_trade(e.u.trade.px, e.u.trade.sz, e.u.trade.time_ms,
                                         kIntervalMs[iv], iv);
            break;
        case PC_EV_CANDLE: {
            const pc_candle& candle = e.u.candle;
            if (candle.interval >= kIntervalCount)
                break;
            if ((e.flags & PC_F_SNAPSHOT) == 0) {
                a.candles[candle.interval].apply(candle);
                break;
            }
            // A snapshot run arrives contiguously, oldest bar first, bracketed BEGIN..END.
            if ((e.flags & PC_F_SNAPSHOT_BEGIN) != 0)
                staged_.clear();
            staged_.push_back(candle);
            if ((e.flags & PC_F_SNAPSHOT_END) != 0) {
                a.candles[candle.interval].backfill(staged_.data(), staged_.size());
                staged_.clear();
            }
            break;
        }
        default:
            break;
    }
}

bool MarketStore::snapshot(uint32_t asset, InstrumentSnapshot& out) const noexcept {
    const AssetMarket* a = find(asset);
    if (a == nullptr) {
        out = InstrumentSnapshot{};
        return false;
    }
    out.asset = asset;
    merge_display_book(a->book, a->bbo, out.book);
    out.bbo = a->bbo;
    out.ctx = a->ctx;
    out.clocks = a->clocks;
    return true;
}

void MarketStore::reset_book(uint32_t asset) noexcept {
    if (AssetMarket* market = find_mut(asset)) {
        market->book = L2Book{};
        market->clocks.book = FeedClock{};
    }
}

void MarketStore::reset(uint32_t asset) noexcept {
    AssetMarket* market = find_mut(asset);
    if (market == nullptr)
        return;
    reset_book(asset);
    market->bbo = Bbo{};
    market->clocks = FeedClocks{};
    for (uint8_t iv = PC_IV_FIRST_VENUE; iv < kIntervalCount; ++iv)
        market->candles[iv].clear();
}

}  // namespace pc::md
