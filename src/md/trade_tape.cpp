#include "md/trade_tape.hpp"

#include <algorithm>

#include "md/candle_series.hpp"

namespace pc::md {

void TradeTape::apply(const pc_trade& trade) noexcept {
    const SeriesWrite write(generation_);
    values_[next_] = trade;
    next_ = (next_ + 1) % kCapacity;
    size_ = std::min(size_ + 1, kCapacity);
}

size_t TradeTape::copy_recent(pc_trade* out, size_t out_cap) const noexcept {
    return read_stable(generation_, [&] {
        const size_t n = std::min(size_, out_cap);
        for (size_t k = 0; k < n; ++k)
            out[k] = values_[(next_ + kCapacity - 1 - k) % kCapacity];
        return n;
    });
}

}  // namespace pc::md
