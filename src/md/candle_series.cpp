#include "md/candle_series.hpp"

#include <algorithm>

namespace pc::md {

void CandleSeries::append(const pc_candle& candle) noexcept {
    if (size_ < kCapacity) {
        values_[(first_ + size_++) % kCapacity] = candle;
    } else {
        values_[first_] = candle;
        first_ = (first_ + 1) % kCapacity;
    }
}

void CandleSeries::apply(const pc_candle& candle) noexcept {
    if (size_ == 0 || candle.open_ms > newest(0).open_ms) {
        const SeriesWrite write(generation_);
        append(candle);
        return;
    }
    // The stream can close out the previous bar just after the next one has opened.
    for (size_t back = 0; back < std::min<size_t>(size_, 4); ++back) {
        if (newest(back).open_ms == candle.open_ms) {
            const SeriesWrite write(generation_);
            newest(back) = candle;
            return;
        }
    }
}

void CandleSeries::clear() noexcept {
    if (size_ == 0)
        return;
    const SeriesWrite write(generation_);
    first_ = 0;
    size_ = 0;
}

void CandleSeries::backfill(const pc_candle* items, size_t count) noexcept {
    if (count == 0)
        return;
    // Merge the two ascending runs from their newest ends into the back of `scratch`, so the
    // newest kCapacity bars survive. Static: 320 KB is too much for the stack.
    static thread_local std::array<pc_candle, kCapacity> scratch;
    size_t i = size_, j = count, n = 0;
    while (n < kCapacity && (i > 0 || j > 0)) {
        bool take_cached = j == 0;
        if (i > 0 && j > 0) {
            const pc_candle& cached = at(i - 1);
            const pc_candle& rest = items[j - 1];
            if (cached.open_ms == rest.open_ms) {
                // Same bucket: the trade count only ever grows, so more trades is newer.
                take_cached = cached.n >= rest.n;
                --(take_cached ? j : i);
            } else {
                take_cached = cached.open_ms > rest.open_ms;
            }
        }
        scratch[kCapacity - 1 - n++] = take_cached ? at(--i) : items[--j];
    }
    const SeriesWrite write(generation_);
    std::copy_n(scratch.begin() + static_cast<std::ptrdiff_t>(kCapacity - n), n, values_.begin());
    first_ = 0;
    size_ = n;
}

void CandleSeries::fold_trade(Px px, Qty sz, uint64_t time_ms, uint64_t interval_ms,
                              uint8_t interval_id) noexcept {
    if (interval_ms == 0)
        return;
    const uint64_t open_ms = time_ms - (time_ms % interval_ms);
    if (size_ && open_ms < newest(0).open_ms)
        return;  // a late print for a bucket that has already closed
    const SeriesWrite write(generation_);
    if (size_ && newest(0).open_ms == open_ms) {
        pc_candle& bar = newest(0);
        bar.c = px;
        bar.h = std::max(bar.h, px);
        bar.l = std::min(bar.l, px);
        bar.v += sz;
        ++bar.n;
        return;
    }
    pc_candle bar{};
    bar.open_ms = open_ms;
    bar.close_ms = open_ms + interval_ms - 1;
    bar.o = bar.h = bar.l = bar.c = px;
    bar.v = sz;
    bar.n = 1;
    bar.interval = interval_id;
    append(bar);
}

size_t CandleSeries::copy_recent(pc_candle* out, size_t out_cap) const noexcept {
    return read_stable(generation_, [&] {
        const size_t n = std::min(size_, out_cap);
        for (size_t k = 0; k < n; ++k)
            out[k] = values_[(first_ + size_ - n + k) % kCapacity];
        return n;
    });
}

}  // namespace pc::md
