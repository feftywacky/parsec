#pragma once
// A ring of the newest candles for one asset and interval. Written by the engine thread and
// read by the UI thread through `copy_recent`, which retries if a write overlapped the copy.
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::md {

class CandleSeries {
public:
    static constexpr size_t kCapacity = 5000;  // the venue's candleSnapshot cap

    // A live bar from the venue's candle stream: replaces the bar it belongs to or opens a
    // new one. A bar older than anything recent is dropped rather than appended out of order.
    void apply(const pc_candle& candle) noexcept;
    // Merges an ascending REST snapshot into the series. Where both hold a bucket, the copy
    // that has seen more trades is the newer one.
    void backfill(const pc_candle* items, size_t count) noexcept;
    // Folds one print into the series, for intervals the venue has no candles for. Buckets
    // with no prints are skipped, not carried forward.
    void fold_trade(Px px, Qty sz, uint64_t time_ms, uint64_t interval_ms,
                    uint8_t interval_id) noexcept;
    void clear() noexcept;

    // Engine thread only.
    [[nodiscard]] size_t size() const noexcept { return size_; }
    [[nodiscard]] const pc_candle& at(size_t index) const noexcept {
        return values_[(first_ + index) % kCapacity];
    }
    // Any thread: copies the newest `out_cap` candles, oldest first; returns how many.
    [[nodiscard]] size_t copy_recent(pc_candle* out, size_t out_cap) const noexcept;

private:
    pc_candle& newest(size_t back) noexcept {
        return values_[(first_ + size_ - 1 - back) % kCapacity];
    }
    void append(const pc_candle& candle) noexcept;

    std::array<pc_candle, kCapacity> values_{};
    size_t first_{};
    size_t size_{};
    std::atomic<uint64_t> generation_{0};  // odd while a write is in progress
};

// Brackets a write so `copy_recent`-style readers can tell their copy overlapped it.
class SeriesWrite {
public:
    explicit SeriesWrite(std::atomic<uint64_t>& generation) noexcept : generation_(generation) {
        generation_.fetch_add(1, std::memory_order_acq_rel);
        std::atomic_signal_fence(std::memory_order_acq_rel);
    }
    ~SeriesWrite() {
        std::atomic_signal_fence(std::memory_order_acq_rel);
        generation_.fetch_add(1, std::memory_order_release);
    }
    SeriesWrite(const SeriesWrite&) = delete;
    SeriesWrite& operator=(const SeriesWrite&) = delete;

private:
    std::atomic<uint64_t>& generation_;
};

// Runs `copy` until it completes without a write overlapping it, and returns its result.
template <typename Copy>
size_t read_stable(const std::atomic<uint64_t>& generation, Copy&& copy) noexcept {
    for (;;) {
        const uint64_t before = generation.load(std::memory_order_acquire);
        if (before & 1)
            continue;
        std::atomic_signal_fence(std::memory_order_acq_rel);
        const size_t n = copy();
        std::atomic_signal_fence(std::memory_order_acq_rel);
        if (generation.load(std::memory_order_acquire) == before)
            return n;
    }
}

}  // namespace pc::md
