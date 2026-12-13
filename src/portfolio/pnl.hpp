#pragma once
#include "core/units.hpp"
#include "parsec/parsec.h"
namespace pc::portfolio {

// `szi` is the signed position size, so the sign of mark - entry flips for a short. Marked to
// the venue's mark price, not the last trade, which is the venue's own definition.
inline Usd unrealized_pnl(Qty szi, Px entry, Px mark) noexcept {
    return notional(mark - entry, szi);
}

inline int32_t roe_bps(Usd pnl, Usd margin) noexcept {
    return margin ? static_cast<int32_t>(static_cast<__int128>(pnl) * 10'000 / margin) : 0;
}

// Realized P&L of the position now held, as opposed to everything the coin has done.
// `complete` is false when the fills ran out before reaching the one that opened it.
struct PositionRealized {
    Usd pnl{};  // net of fees
    Usd fees{};
    uint32_t fills{};
    bool complete{};
};

// Walks `fills` (this coin's, NEWEST first) back from the current signed size `szi`, undoing
// each, and stops at the one that opened the position: the fill before which the size was
// flat, or the one that flipped it through zero. Earlier fills belong to a previous position.
// A flip's closed P&L is the old position's, and its fee is split pro rata with the share
// for the size it opened counted here.
//
// `Fill` is anything with is_buy, qty (unsigned), closed_pnl and fee.
template <class Fill>
PositionRealized realized_since_open(Qty szi, const Fill* const* fills, size_t n) noexcept {
    PositionRealized out{};
    if (szi == 0) {
        out.complete = true;
        return out;
    }
    Qty size = szi;
    for (size_t i = 0; i < n; ++i) {
        const Fill& f = *fills[i];
        if (f.qty <= 0)
            continue;
        const Qty before = size - (f.is_buy ? f.qty : -f.qty);
        ++out.fills;
        if (before != 0 && (before > 0) != (size > 0)) {
            const Qty opened = size < 0 ? -size : size;
            const Usd fee = static_cast<Usd>(static_cast<__int128>(f.fee) * opened / f.qty);
            out.pnl -= fee;
            out.fees += fee;
            out.complete = true;
            return out;
        }
        // `fee` already includes any builder fee; a maker rebate is a negative fee.
        out.pnl += f.closed_pnl - f.fee;
        out.fees += f.fee;
        if (before == 0) {
            out.complete = true;
            return out;
        }
        size = before;
    }
    return out;
}

}  // namespace pc::portfolio
