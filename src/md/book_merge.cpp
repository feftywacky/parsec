#include "md/book_merge.hpp"

#include <algorithm>

namespace pc::md {
namespace {

// True if `px` is closer to the spread than `reference` on `side`.
bool better(Px px, Px reference, Side side) noexcept {
    return side == Side::Buy ? px > reference : px < reference;
}

// The smallest gap between adjacent levels: the ladder's price grid, or 0 if unknown.
Px grid_step(const L2Book& book) noexcept {
    Px step = 0;
    const auto scan = [&step](const pc_level* levels, uint8_t count) {
        for (uint8_t i = 1; i < count; ++i) {
            const Px gap = abs_px(levels[i].px - levels[i - 1].px);
            if (gap > 0 && (step == 0 || gap < step))
                step = gap;
        }
    };
    scan(book.bids().data(), book.bid_count());
    scan(book.asks().data(), book.ask_count());
    return step;
}

// Moves `px` onto the grid through `anchor`, rounding away from the spread: down for a bid,
// up for an ask, which is the bucket an aggregated ladder files that price under.
Px snap_to_grid(Px px, Px anchor, Px step, Side side) noexcept {
    if (step <= 0)
        return px;
    Px k = (px - anchor) / step;
    const Px rem = (px - anchor) % step;
    if (side == Side::Buy && rem < 0)
        --k;
    else if (side == Side::Sell && rem > 0)
        ++k;
    return anchor + k * step;
}

void merge_side(Side side, const pc_level* levels, uint8_t count, const pc_level* touch_level,
                Px step, pc_level* out, uint8_t& n) noexcept {
    n = 0;
    Px touch = 0;
    if (touch_level != nullptr && touch_level->sz > 0) {
        touch =
            count > 0 ? snap_to_grid(touch_level->px, levels[0].px, step, side) : touch_level->px;
        const bool in_ladder = std::any_of(levels, levels + count,
                                           [touch](const pc_level& l) { return l.px == touch; });
        // The bbo's size replaces the ladder's only where both mean the same price level; a
        // snapped touch keeps the size of the bucket it fell into.
        if (!in_ladder || touch == touch_level->px)
            out[n++] = pc_level{touch, touch_level->sz};
    }
    for (uint8_t i = 0; i < count && n < PC_MAX_LEVELS; ++i) {
        const pc_level& level = levels[i];
        const bool traded_through = touch != 0 && better(level.px, touch, side);
        const bool deeper_than_last = n == 0 || better(out[n - 1].px, level.px, side);
        if (level.sz > 0 && !traded_through && deeper_than_last)
            out[n++] = level;
    }
}

}  // namespace

void merge_display_book(const L2Book& book, const Bbo& bbo, L2Book& out) noexcept {
    // A bbo older than the ladder has nothing to add: the ladder already reflects it.
    const bool fresh = bbo.exch_time_ms() >= book.exch_time_ms();
    const bool fresh_bid = fresh && bbo.has_execution_bid();
    const bool fresh_ask = fresh && bbo.has_execution_ask();
    const Px step = grid_step(book);

    pc_l2 merged{};
    merge_side(Side::Buy, book.bids().data(), book.bid_count(),
               fresh_bid ? &bbo.value.bid : nullptr, step, merged.bids, merged.n_bid);
    merge_side(Side::Sell, book.asks().data(), book.ask_count(),
               fresh_ask ? &bbo.value.ask : nullptr, step, merged.asks, merged.n_ask);

    // Two sources can disagree for a moment. Keep the side the fresh bbo vouches for and trim
    // the other back until the ladder is uncrossed.
    if (merged.n_bid > 0 && merged.n_ask > 0 && merged.bids[0].px >= merged.asks[0].px) {
        const Px best_bid = merged.bids[0].px, best_ask = merged.asks[0].px;
        if (fresh_bid) {
            merged.n_ask = static_cast<uint8_t>(
                std::remove_if(merged.asks, merged.asks + merged.n_ask,
                               [best_bid](const pc_level& l) { return l.px <= best_bid; }) -
                merged.asks);
        } else {
            merged.n_bid = static_cast<uint8_t>(
                std::remove_if(merged.bids, merged.bids + merged.n_bid,
                               [best_ask](const pc_level& l) { return l.px >= best_ask; }) -
                merged.bids);
        }
    }
    out.apply(merged, std::max(book.exch_time_ms(), bbo.exch_time_ms()),
              std::max(book.recv_time_ns(), bbo.recv_time_ns()));
}

}  // namespace pc::md
