#pragma once
// Best bid and offer from the `bbo` feed: the fastest view of the touch, and the price a
// marketable order is checked against.
#include <cstdint>
#include <type_traits>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::md {

class Bbo {
public:
    void apply(const pc_bbo& update, uint64_t exch_time_ms, uint64_t recv_time_ns) noexcept {
        value = update;
        exch_time_ms_ = exch_time_ms;
        recv_time_ns_ = recv_time_ns;
    }

    [[nodiscard]] bool has_execution_bid() const noexcept { return value.has_bid; }
    [[nodiscard]] bool has_execution_ask() const noexcept { return value.has_ask; }
    // 0 when that side is empty.
    [[nodiscard]] Px execution_bid_px() const noexcept { return value.has_bid ? value.bid.px : 0; }
    [[nodiscard]] Px execution_ask_px() const noexcept { return value.has_ask ? value.ask.px : 0; }
    [[nodiscard]] Qty execution_bid_sz() const noexcept { return value.has_bid ? value.bid.sz : 0; }
    [[nodiscard]] Px execution_mid() const noexcept {
        return value.has_bid && value.has_ask ? value.bid.px + (value.ask.px - value.bid.px) / 2
                                              : 0;
    }
    [[nodiscard]] uint64_t exch_time_ms() const noexcept { return exch_time_ms_; }
    [[nodiscard]] uint64_t recv_time_ns() const noexcept { return recv_time_ns_; }

    pc_bbo value{};

private:
    uint64_t exch_time_ms_{};
    uint64_t recv_time_ns_{};
};
static_assert(std::is_trivially_copyable_v<Bbo>);

}  // namespace pc::md
