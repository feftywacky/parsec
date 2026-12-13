#pragma once
// A ring of the most recent prints for one asset; same threading contract as CandleSeries.
#include <array>
#include <atomic>
#include <cstddef>

#include "parsec/parsec.h"

namespace pc::md {

class TradeTape {
public:
    static constexpr size_t kCapacity = 512;

    void apply(const pc_trade& trade) noexcept;
    // Any thread: copies the newest `out_cap` prints, newest first; returns how many.
    [[nodiscard]] size_t copy_recent(pc_trade* out, size_t out_cap) const noexcept;

private:
    std::array<pc_trade, kCapacity> values_{};
    size_t next_{};
    size_t size_{};
    std::atomic<uint64_t> generation_{0};
};

}  // namespace pc::md
