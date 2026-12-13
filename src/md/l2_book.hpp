#pragma once
// One side-by-side price ladder, replaced whole on every update: bids descending, asks
// ascending, best level first.
#include <array>
#include <cstdint>
#include <type_traits>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::md {

class L2Book {
public:
    static constexpr uint8_t kMaxLevels = PC_MAX_LEVELS;

    // What a marketable order of `requested` size would do against this side of the book.
    struct Sweep {
        Px avg_px{};
        Qty filled{};
        Usd notional{};
        Qty unfilled{};  // what the visible depth could not absorb
    };

    void apply(const pc_l2& update, uint64_t exch_time_ms, uint64_t recv_time_ns) noexcept;

    [[nodiscard]] const std::array<pc_level, kMaxLevels>& bids() const noexcept { return bids_; }
    [[nodiscard]] const std::array<pc_level, kMaxLevels>& asks() const noexcept { return asks_; }
    [[nodiscard]] uint8_t bid_count() const noexcept { return n_bid_; }
    [[nodiscard]] uint8_t ask_count() const noexcept { return n_ask_; }
    // 0 when that side (or, for mid and spread, either side) is empty.
    [[nodiscard]] Px best_bid() const noexcept { return n_bid_ ? bids_[0].px : 0; }
    [[nodiscard]] Px best_ask() const noexcept { return n_ask_ ? asks_[0].px : 0; }
    [[nodiscard]] Px mid() const noexcept;
    [[nodiscard]] Px spread() const noexcept;
    // Size resting at `px` or better on the side a `side` order would trade against.
    [[nodiscard]] Qty depth_within(Px px, Side side) const noexcept;
    [[nodiscard]] Sweep sweep(Side side, Qty requested) const noexcept;
    [[nodiscard]] uint64_t exch_time_ms() const noexcept { return exch_time_ms_; }
    [[nodiscard]] uint64_t recv_time_ns() const noexcept { return recv_time_ns_; }

private:
    std::array<pc_level, kMaxLevels> bids_{};
    std::array<pc_level, kMaxLevels> asks_{};
    uint8_t n_bid_{};
    uint8_t n_ask_{};
    uint64_t exch_time_ms_{};
    uint64_t recv_time_ns_{};
};
static_assert(std::is_trivially_copyable_v<L2Book>);

}  // namespace pc::md
