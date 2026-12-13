#pragma once
// A position's place in the portfolio snapshot and its liquidation price, shared by the
// positions table and the chart so the two can never show different numbers.
#include <cstdint>

#include "app/ui_bridge.hpp"
#include "core/units.hpp"
#include "parsec/parsec.h"
#include "portfolio/order_preview.hpp"

namespace pc::ui {

// The position held on `asset`, or null when flat.
inline const portfolio::Position* find_position(const app::PortfolioSnapshot& portfolio,
                                                uint32_t asset) noexcept {
    for (uint32_t i = 0; i < portfolio.position_count; ++i) {
        if (portfolio.positions[i].asset == asset)
            return &portfolio.positions[i];
    }
    return nullptr;
}

// The venue's liquidation price when it has published one, otherwise this client's estimate
// (and `*is_estimate` is set so the caller can label it). The venue reports none for the
// first snapshot or two after opening, which is exactly when a trader goes looking for it.
inline Px liquidation_px(const pc_position& p, const app::PortfolioSnapshot& portfolio,
                         uint32_t max_leverage, bool* is_estimate) noexcept {
    if (is_estimate != nullptr)
        *is_estimate = false;
    if (p.liq_px > 0)
        return p.liq_px;
    const Usd rate = portfolio::maintenance_rate_for_max_leverage(max_leverage);
    if (p.szi == 0 || p.entry_px <= 0 || !portfolio.account_valid || rate <= 0)
        return 0;
    // Isolated: only the position's own margin stands behind it. Cross: the whole account's
    // equity does, less what every cross position must keep posted.
    const Usd margin_available =
        p.is_cross ? portfolio.account.account_value - portfolio.account.cross_maintenance_margin
                   : p.margin_used - portfolio::maintenance_margin(p.position_value, rate);
    if (margin_available < 0)
        return 0;
    const Px estimate =
        portfolio::estimated_liquidation_price(p.entry_px, p.szi, margin_available, rate);
    if (estimate > 0 && is_estimate != nullptr)
        *is_estimate = true;
    return estimate;
}

}  // namespace pc::ui
