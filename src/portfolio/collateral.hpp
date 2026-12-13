#pragma once

#include <algorithm>

#include "core/units.hpp"
#include "parsec/parsec.h"
#include "portfolio/order_preview.hpp"

namespace pc::portfolio {

// The USDC in the account that is not deployed as perp equity. The venue runs one USDC pool:
// the spot USDC `total` is every USDC the account holds, perp equity included, so
// `total - accountValue` is what sits idle.
//
// Not `total - hold`: `hold` is right for a displayed balance but lags the mark, and ran
// about $20 off the venue's own margin answer on a measured account.
inline Usd undeployed_usdc(Usd account_value, const pc_spot& spot) noexcept {
    return std::max<Usd>(0, spot.total - account_value);
}

// Free collateral: what can back a NEW position. `withdrawable` is the perp side's answer and
// misses the USDC not yet deployed into perps; adding the undeployed balance reproduces the
// venue's own `availableToTrade` for the opening side to within cents
// (tests/cpp/test_collateral.cpp holds a measured snapshot).
//
// `account_value` is `marginSummary.accountValue`, cross and isolated alike: isolated
// collateral is deployed too. Until a spot snapshot arrives this is `withdrawable` alone,
// since understating free margin blocks an order while overstating it lets one through for
// the venue to reject.
inline Usd free_collateral(Usd account_value, Usd withdrawable, const pc_spot& spot,
                           bool spot_valid) noexcept {
    const Usd perp = std::max<Usd>(0, withdrawable);
    return spot_valid ? perp + undeployed_usdc(account_value, spot) : perp;
}

inline Usd free_collateral(const pc_account& account, const pc_spot& spot,
                           bool spot_valid) noexcept {
    return free_collateral(account.account_value, account.withdrawable, spot, spot_valid);
}

// The USDC posted to open a position: entry notional over leverage. Unlike `margin_used`,
// the venue's marked-to-market requirement, it does not move with the price or fold open
// P&L into what reads like a deposit.
//
// Approximate for a position built at several leverage settings or topped up with isolated
// margin: the venue publishes only the average entry price and the current leverage.
inline Usd position_cost_basis(const pc_position& p) noexcept {
    const Qty abs_size = p.szi < 0 ? -p.szi : p.szi;
    return initial_margin(notional(p.entry_px, abs_size), p.leverage);
}

// Free collateral with open P&L taken out: the cash in the account rather than the venue's
// marked-to-market buying power.
//
//     cash = undeployed + (account_value - total_unrealized) - total_cost_basis
//
// Not `free_collateral() - total_unrealized`: free collateral only holds the part of an open
// gain that is not re-locked as margin, which at 1x is none of it. Capped at `free`, which
// also nets out margin held by resting orders, something no position figure can see.
inline Usd cash_collateral(Usd free, Usd account_value, Usd total_unrealized, Usd total_cost_basis,
                           const pc_spot& spot, bool spot_valid) noexcept {
    const Usd idle = spot_valid ? undeployed_usdc(account_value, spot) : 0;
    const Usd cash = idle + (account_value - total_unrealized) - total_cost_basis;
    return std::max<Usd>(0, std::min(cash, free));
}

}  // namespace pc::portfolio
