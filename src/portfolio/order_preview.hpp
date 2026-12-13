#pragma once

#include <algorithm>
#include <cstdint>
#include <limits>

#include "core/units.hpp"

namespace pc::portfolio {

// The ticket's arithmetic, in fixed point and free of ImGui so it can be tested.
inline Usd initial_margin(Usd order_value, uint32_t leverage) noexcept {
    if (order_value <= 0 || leverage == 0)
        return 0;
    return static_cast<Usd>(static_cast<__int128>(order_value) / leverage);
}

inline Usd fee_estimate(Usd order_value, int64_t rate_1e8) noexcept {
    if (order_value == 0 || rate_1e8 == 0)
        return 0;
    const __int128 value = static_cast<__int128>(order_value) * rate_1e8 / kScale;
    if (value > std::numeric_limits<Usd>::max())
        return std::numeric_limits<Usd>::max();
    if (value < std::numeric_limits<Usd>::min())
        return std::numeric_limits<Usd>::min();
    return static_cast<Usd>(value);
}

// A USDC notional as a quantity of the coin. The venue's `availableToTrade` is margin, not
// a notional: do not pass it here.
inline Qty qty_from_notional(Usd value, Px price) noexcept {
    if (value <= 0 || price <= 0)
        return 0;
    const __int128 qty = static_cast<__int128>(value) * kScale / price;
    if (qty > std::numeric_limits<Qty>::max())
        return std::numeric_limits<Qty>::max();
    return static_cast<Qty>(qty);
}

// What the trader fixed when they last set the size: a number of coins, a USDC amount, or a
// share of the most the account can trade. The other two follow from it as the price, the
// leverage, the margin mode or the side change.
enum class SizeBy : uint8_t { Coins, Usd, Pct };

struct SizeIntent {
    SizeBy by{SizeBy::Coins};
    Qty coins{};  // Coins
    Usd usd{};    // Usd
    int pct{};    // Pct, 0..100
};

// The order size, in coins, that `intent` means right now. `price` is what the order trades at
// and `max_qty` the most this side can trade.
inline Qty resolve_size(const SizeIntent& intent, Px price, Qty max_qty) noexcept {
    switch (intent.by) {
        case SizeBy::Usd:
            return qty_from_notional(intent.usd, price);
        case SizeBy::Pct:
            if (max_qty <= 0)
                return 0;
            return static_cast<Qty>(static_cast<__int128>(max_qty) *
                                    std::clamp(intent.pct, 0, 100) / 100);
        case SizeBy::Coins:
            break;
    }
    return std::max<Qty>(intent.coins, 0);
}

// Where the % slider sits for a size that was typed, so it never claims a share the size is not.
inline int pct_of_max(Qty size, Qty max_qty) noexcept {
    if (size <= 0 || max_qty <= 0)
        return 0;
    const __int128 pct = static_cast<__int128>(size) * 100 / max_qty;
    return pct > 100 ? 100 : static_cast<int>(pct);
}

// The venue's maintenance margin is half the initial margin at max leverage on the base
// tier. Margin tiers change the rate for a large position, so results are estimates.
inline Usd maintenance_rate_for_max_leverage(uint32_t max_leverage) noexcept {
    if (max_leverage == 0)
        return 0;
    const uint64_t denominator = static_cast<uint64_t>(max_leverage) * 2;
    return static_cast<Usd>(static_cast<uint64_t>(kScale) / denominator);
}

// The maintenance margin for `position_value` of notional, long or short.
inline Usd maintenance_margin(Usd position_value, Usd maintenance_rate_1e8) noexcept {
    const __int128 value = position_value < 0 ? -static_cast<__int128>(position_value)
                                              : static_cast<__int128>(position_value);
    return static_cast<Usd>(value * maintenance_rate_1e8 / kScale);
}

// A move of the coin's price as the POSITION sees it: `leverage` times as far, because the
// margin behind it is only the notional over leverage. `pct_1e8` is a signed kScale-scaled
// fraction of the entry price.
inline int64_t roe_from_price_move(int64_t pct_1e8, uint32_t leverage) noexcept {
    if (leverage == 0)
        return pct_1e8;
    const __int128 value = static_cast<__int128>(pct_1e8) * leverage;
    if (value > std::numeric_limits<int64_t>::max())
        return std::numeric_limits<int64_t>::max();
    if (value < std::numeric_limits<int64_t>::min())
        return std::numeric_limits<int64_t>::min();
    return static_cast<int64_t>(value);
}

// True when a stop sits at or beyond the liquidation price, so the venue closes the position
// before the stop can trigger. `signed_size` is positive for a long. An unknown liquidation
// price is never reported as unsafe.
inline bool stop_beyond_liquidation(Px stop_px, Px liquidation_px, Qty signed_size) noexcept {
    if (stop_px <= 0 || liquidation_px <= 0 || signed_size == 0)
        return false;
    return signed_size > 0 ? stop_px <= liquidation_px : stop_px >= liquidation_px;
}

// The venue's documented liquidation-price formula. `margin_available` is the margin left
// after the maintenance requirement; `signed_size` is positive for a long.
inline Px estimated_liquidation_price(Px entry_px, Qty signed_size, Usd margin_available,
                                      Usd maintenance_rate_1e8) noexcept {
    if (entry_px <= 0 || signed_size == 0 || margin_available < 0 || maintenance_rate_1e8 < 0 ||
        maintenance_rate_1e8 >= kScale)
        return 0;

    const __int128 size =
        signed_size < 0 ? -static_cast<__int128>(signed_size) : static_cast<__int128>(signed_size);
    const __int128 side = signed_size > 0 ? 1 : -1;
    const __int128 denominator = static_cast<__int128>(kScale) - side * maintenance_rate_1e8;
    if (denominator <= 0)
        return 0;

    // Margin over size has price units; the two scale factors keep it in fixed point.
    const __int128 move =
        static_cast<__int128>(margin_available) * kScale * kScale / (size * denominator);
    const __int128 result = static_cast<__int128>(entry_px) - side * move;
    if (result <= 0 || result > std::numeric_limits<Px>::max())
        return 0;
    return static_cast<Px>(result);
}

}  // namespace pc::portfolio
