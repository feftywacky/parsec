#pragma once
#include <cstdint>

#include "core/units.hpp"
#include "md/l2_book.hpp"
namespace pc::exec {

// What sweeping the visible book would do for a taker order.
struct SlippageEstimate {
    Px avg_px{};     // volume-weighted
    Qty filled{};    // what the visible book can absorb
    Qty unfilled{};  // the rest of the request
    Usd notional{};
    int32_t slippage_bps{};  // avg_px vs `reference`, positive = worse for the trader
    bool full_fill{};
};

// What a limit order would do against the visible book. It is not a sweep: only the depth at
// or better than its limit is taken, and the remainder rests at the limit.
struct LimitFillEstimate {
    Px avg_px{};             // of the part that crosses; 0 when none does
    Qty immediate{};         // crosses now
    Qty resting{};           // would rest at the limit
    Usd notional{};          // of the part that crosses
    int32_t slippage_bps{};  // avg_px vs `reference`, positive = worse for the trader
};

// `reference` is the price slippage is measured from: the touch or mid the ticket prices at.
class SlippageModel {
public:
    static SlippageEstimate estimate(const md::L2Book& book, Side side, Qty requested,
                                     Px reference) noexcept;

    static LimitFillEstimate estimate_limit(const md::L2Book& book, Side side, Qty requested,
                                            Px limit_px, Px reference) noexcept;
};

}  // namespace pc::exec
