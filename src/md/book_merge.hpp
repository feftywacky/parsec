#pragma once
// The book the UI draws: the `l2` ladder (20 levels a side, refreshed about twice a second)
// with the faster `bbo` feed laid over its top. The touch then moves at bbo speed, and levels
// the market has traded through since the ladder was built are dropped rather than shown.
//
// When the ladder is aggregated its prices sit on a coarser grid than the bbo's. The touch is
// then snapped into the bucket that contains it and the bucket keeps its own size, so the
// ladder never shows an off-grid row. The result is never crossed.
#include "md/bbo.hpp"
#include "md/l2_book.hpp"

namespace pc::md {

void merge_display_book(const L2Book& book, const Bbo& bbo, L2Book& out) noexcept;

}  // namespace pc::md
