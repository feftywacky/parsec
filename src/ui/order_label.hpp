#pragma once
// How an order describes itself in a table cell, shared by Open Orders and Order History so
// an order is not called one thing while it rests and another once it is done.
#include <cstdio>

#include "parsec/parsec.h"
#include "ui/ui_event_store.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {

inline const char* type_text(const OrderRow& r) noexcept {
    if (!r.is_trigger)
        return "Limit";
    if (r.tpsl == PC_TPSL_TP)
        return r.is_market_trigger ? "Take Profit Market" : "Take Profit Limit";
    if (r.tpsl == PC_TPSL_SL)
        return r.is_market_trigger ? "Stop Market" : "Stop Limit";
    return r.is_market_trigger ? "Trigger Market" : "Trigger Limit";
}

// A reduce-only order can only close, and its side says which way the position points.
inline const char* direction_text(const OrderRow& r) noexcept {
    if (r.reduce_only)
        return r.is_buy ? "Close Short" : "Close Long";
    return r.is_buy ? "Open Long" : "Open Short";
}

// The size still resting. A TP/SL placed on a whole position has no size of its own: the
// venue reports it as zero and sizes it from the position when it fires.
inline const char* order_size_text(const OrderRow& r, uint8_t sz_decimals, char* out,
                                   size_t cap) noexcept {
    if (r.is_trigger && r.sz == 0) {
        std::snprintf(out, cap, "position");
        return out;
    }
    return format_qty(r.sz, sz_decimals, out, cap);
}

// "Price above 0.19948": the condition the venue is watching. A buy trigger closes a short,
// so its stop fires above and its take-profit below; a sell trigger is the mirror.
inline void trigger_condition(const OrderRow& r, uint8_t sz_decimals, char* out,
                              size_t cap) noexcept {
    if (!r.is_trigger || r.trigger_px <= 0) {
        std::snprintf(out, cap, "--");
        return;
    }
    char px[32];
    const bool above = (r.tpsl == PC_TPSL_SL) == r.is_buy;
    std::snprintf(out, cap, "Price %s %s", above ? "above" : "below",
                  format_px(r.trigger_px, sz_decimals, px, sizeof(px)));
}

}  // namespace pc::ui
