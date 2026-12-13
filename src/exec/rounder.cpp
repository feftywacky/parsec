#include "exec/rounder.hpp"

#include <algorithm>
#include <cstdint>

namespace pc::exec {
namespace {

// Decimal digits in |x|; at least 1. Integer-only, so it is exact for every Px.
int digits_px(Px x) noexcept {
    x = abs_px(x);
    int n = 1;
    while (x >= 10) {
        x /= 10;
        ++n;
    }
    return n;
}

// 10^n, with n clamped so that it cannot overflow.
Px pow10(int n) noexcept {
    n = std::clamp(n, 0, 18);
    Px r = 1;
    while (n--)
        r *= 10;
    return r;
}

Px floor_to(Px x, Px step) noexcept {
    return x / step * step;
}

Px ceil_to(Px x, Px step) noexcept {
    return ((x + step - 1) / step) * step;
}

// The decimal-place rule as a step on the 1e8 grid: at most (6 - szDecimals) decimals.
Px decimal_step_for(AssetPrecision p) noexcept {
    const unsigned allowed_decimals = 6u - std::min<unsigned>(p.sz_decimals, 6);
    return pow10(8 - static_cast<int>(allowed_decimals));
}

// The significant-figure rule as a step at x's magnitude: at most five. A value of five
// digits or fewer is not restricted by it.
Px sig_fig_step_for(Px x) noexcept {
    const int d = digits_px(x);
    return d > 5 ? pow10(d - 5) : 1;
}

}  // namespace

Qty Rounder::round_sz(Qty raw, AssetPrecision p) noexcept {
    const auto decimals = std::min<uint8_t>(p.sz_decimals, 8);
    const Px step = pow10(8 - decimals);
    return floor_to(raw, step);
}

// Written independently of round_px, so that tests can check one against the other.
bool Rounder::is_valid_px(Px px, AssetPrecision p) noexcept {
    if (px <= 0)
        return false;
    if (px % decimal_step_for(p) != 0)
        return false;
    if (px % kScale == 0)
        return true;  // integer price: sig-fig rule exempted
    return px % sig_fig_step_for(px) == 0;
}

// Rounds `raw` in the mode's direction (down for a passive buy or an aggressive sell, up
// otherwise) onto the coarsest grid that makes it valid. The significant-figure step is
// recomputed from each candidate, because rounding can carry into a new digit (999 -> 1000).
// Not "five significant figures, then N decimals": that order would chop an integer price
// such as 123456, which is valid as it stands. The steps only grow, so this settles within a
// few passes.
Px Rounder::round_px(Px raw, Side side, AssetPrecision p, RoundMode mode) noexcept {
    if (raw <= 0)
        return 0;

    const bool round_up = (side == Side::Buy) == (mode == RoundMode::Aggressive);
    const Px decimal_step = decimal_step_for(p);

    Px candidate = round_up ? ceil_to(raw, decimal_step) : floor_to(raw, decimal_step);
    if (candidate <= 0)
        return round_up ? decimal_step : 0;

    for (int iter = 0; iter < 8; ++iter) {
        if (candidate % kScale == 0)
            break;  // an integer price is always valid
        const Px sig_step = sig_fig_step_for(candidate);
        if (candidate % sig_step == 0)
            break;  // within five significant figures

        // The coarser rule. Both steps are powers of ten, so it satisfies the finer one too.
        const Px combined_step = std::max(decimal_step, sig_step);
        const Px next = round_up ? ceil_to(raw, combined_step) : floor_to(raw, combined_step);
        if (next == candidate)
            break;  // converged
        candidate = next;
    }
    return candidate;
}

Px Rounder::marketable_px(Px ref, Side side, uint32_t bps, AssetPrecision p) noexcept {
    const __int128 delta = static_cast<__int128>(ref) * bps / 10'000;
    const Px raw = side == Side::Buy ? ref + static_cast<Px>(delta) : ref - static_cast<Px>(delta);
    return round_px(raw, side, p, RoundMode::Aggressive);
}

}  // namespace pc::exec
