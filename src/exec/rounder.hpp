#pragma once
#include <cstdint>

#include "core/units.hpp"
namespace pc::exec {

// Passive rounds away from the market (a buy down, a sell up); Aggressive rounds into it.
enum class RoundMode : uint8_t { Passive, Aggressive };

struct AssetPrecision {
    uint8_t sz_decimals{};
};

// The venue's precision rules, applied to orders (market data is kept at full resolution).
// A price must have at most 5 significant figures AND at most (6 - szDecimals) decimals,
// except that an integer price is always allowed. All in fixed point: no floats.
class Rounder {
public:
    static Qty round_sz(Qty raw, AssetPrecision precision) noexcept;
    static Px round_px(Px raw, Side side, AssetPrecision precision,
                       RoundMode mode = RoundMode::Passive) noexcept;
    // Whether `px` satisfies the price rule, checked without the rounding code.
    static bool is_valid_px(Px px, AssetPrecision precision) noexcept;

    // The limit for an IOC "market order": `reference` moved `slippage_bps` against the trader
    // and rounded Aggressive. The default of 5% matches the venue's own SDKs.
    static Px marketable_px(Px reference, Side side, uint32_t slippage_bps,
                            AssetPrecision precision) noexcept;
    static Px marketable_px(Px reference, Side side, AssetPrecision precision) noexcept {
        return marketable_px(reference, side, kDefaultSlippageBps, precision);
    }

    static constexpr uint32_t kDefaultSlippageBps = 500;
};

}  // namespace pc::exec
