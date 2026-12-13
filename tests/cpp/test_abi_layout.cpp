// The C++ half of the FFI layout contract; rust/src/ffi/types.rs asserts the same numbers. If
// either side's structs drift, one of the two builds fails instead of the two halves
// misreading each other's memory.
#include <doctest/doctest.h>

#include <cstddef>
#include <type_traits>

#include "parsec/parsec.h"

static_assert(sizeof(pc_px) == 8 && sizeof(pc_qty) == 8 && sizeof(pc_usd) == 8);
static_assert(sizeof(pc_req_id) == 8);

// The event header: kind + flags + asset | req_id | exch_time_ms | recv_time_ns.
static_assert(offsetof(pc_event, kind) == 0);
static_assert(offsetof(pc_event, flags) == 2);
static_assert(offsetof(pc_event, asset) == 4);
static_assert(offsetof(pc_event, req_id) == 8);
static_assert(offsetof(pc_event, exch_time_ms) == 16);
static_assert(offsetof(pc_event, recv_time_ns) == 24);
static_assert(offsetof(pc_event, u) == 32);
static_assert(alignof(pc_event) == 8);

static_assert(sizeof(pc_level) == 16);
static_assert(sizeof(pc_l2) == 776);
static_assert(sizeof(pc_bbo) == 40);
static_assert(sizeof(pc_trade) == 40);
static_assert(sizeof(pc_candle) == 64);
static_assert(sizeof(pc_asset_ctx) == 56);
static_assert(sizeof(pc_asset_data) == 48);
static_assert(sizeof(pc_fee_rates) == 16);
static_assert(sizeof(pc_order_update) == 56);
static_assert(sizeof(pc_fill) == 56);
static_assert(sizeof(pc_position) == 72);
static_assert(sizeof(pc_account) == 48);
static_assert(sizeof(pc_spot) == 16);
static_assert(sizeof(pc_order_ack) == 224);
static_assert(sizeof(pc_conn) == 12);
static_assert(sizeof(pc_rate) == 16);
static_assert(sizeof(pc_error) == 196);
static_assert(sizeof(pc_funding) == 32);
// The book is the largest payload, so it alone sets the size of every event.
static_assert(sizeof(pc_event) == 32 + sizeof(pc_l2));

static_assert(sizeof(pc_order) == 56);
static_assert(sizeof(pc_order_req) == 232);
static_assert(sizeof(pc_config) == 528);
static_assert(sizeof(pc_error::msg) == PC_ERR_LEN && sizeof(pc_order_ack::err) == PC_ERR_LEN);
static_assert(PC_COIN_LEN == 16 && PC_MAX_LEVELS == 24);

// Nothing that crosses the boundary may own memory or have a vtable.
static_assert(std::is_trivially_copyable_v<pc_event> && std::is_standard_layout_v<pc_event>);
static_assert(std::is_trivially_copyable_v<pc_order_req> &&
              std::is_standard_layout_v<pc_order_req>);
static_assert(std::is_standard_layout_v<pc_config>);

TEST_CASE("the linked Rust library speaks the header's ABI version") {
    CHECK(PC_ABI_VERSION == 4u);
    CHECK(pc_abi_version() == PC_ABI_VERSION);
}
