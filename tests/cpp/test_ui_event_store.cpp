#include <doctest/doctest.h>

#include <cstdint>
#include <initializer_list>
#include <memory>

#include "app/ui_bridge.hpp"
#include "ui/ui_event_store.hpp"

// The store belongs to the UI library, which the tests do not link because it needs a
// window, so its one source file is compiled into this test.
#include "ui/ui_event_store.cpp"

namespace {

using pc::app::UiBridge;
using pc::app::UiEvent;
using pc::ui::UiEventStore;

constexpr uint64_t kSecond = 1'000'000'000;

UiEvent order(uint64_t oid, uint16_t status, uint16_t flags, pc_qty sz = 100'000'000) {
    UiEvent ev{};
    ev.kind = pc::app::UiEventKind::OrderUpdate;
    ev.asset = 0;
    ev.flags = flags;
    ev.u.order_update.oid = oid;
    ev.u.order_update.status = status;
    ev.u.order_update.sz = sz;
    ev.u.order_update.orig_sz = sz;
    return ev;
}

// The venue's answer to "what is resting now", as the network layer brackets it.
void push_snapshot(UiBridge& bridge, std::initializer_list<uint64_t> oids) {
    if (oids.size() == 0) {
        bridge.push_event(
            order(0, PC_ORD_UNKNOWN, PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN | PC_F_SNAPSHOT_END));
        return;
    }
    size_t i = 0;
    for (const uint64_t oid : oids) {
        uint16_t flags = PC_F_SNAPSHOT;
        if (i == 0)
            flags |= PC_F_SNAPSHOT_BEGIN;
        if (++i == oids.size())
            flags |= PC_F_SNAPSHOT_END;
        bridge.push_event(order(oid, PC_ORD_OPEN, flags));
    }
}

bool resting(const UiEventStore& store, uint64_t oid) {
    for (size_t i = 0; i < store.open_order_count(); ++i) {
        if (store.open_order_at(i).oid == oid)
            return true;
    }
    return false;
}

struct Fixture {
    std::unique_ptr<UiBridge> bridge = std::make_unique<UiBridge>();
    std::unique_ptr<UiEventStore> store = std::make_unique<UiEventStore>();
    void drain(uint64_t at_ns) { store->drain(*bridge, at_ns); }
};

}  // namespace

TEST_CASE("an open-orders snapshot is the whole list, wherever the orders were placed") {
    Fixture f;
    push_snapshot(*f.bridge, {1, 2, 3});
    f.drain(10 * kSecond);
    CHECK(f.store->open_order_count() == 3);

    // Two were cancelled from another client: the next snapshot simply lacks them.
    push_snapshot(*f.bridge, {2});
    f.drain(14 * kSecond);
    CHECK(f.store->open_order_count() == 1);
    CHECK(resting(*f.store, 2));

    push_snapshot(*f.bridge, {});
    f.drain(18 * kSecond);
    CHECK(f.store->open_order_count() == 0);
}

TEST_CASE("an order placed while a poll was in flight is not dropped by that poll") {
    Fixture f;
    f.bridge->push_event(order(7, PC_ORD_OPEN, 0));
    f.drain(10 * kSecond);
    REQUIRE(resting(*f.store, 7));

    // Read from the venue before the order existed, delivered just after it.
    push_snapshot(*f.bridge, {});
    f.drain(10 * kSecond + kSecond / 2);
    CHECK(resting(*f.store, 7));

    // A later snapshot is the venue's word again: there, the order stays...
    push_snapshot(*f.bridge, {7});
    f.drain(14 * kSecond);
    CHECK(resting(*f.store, 7));
    // ...and gone from it, the order goes.
    push_snapshot(*f.bridge, {});
    f.drain(18 * kSecond);
    CHECK(f.store->open_order_count() == 0);
}

TEST_CASE("a cancel is not undone by a snapshot taken before it") {
    Fixture f;
    push_snapshot(*f.bridge, {5});
    f.drain(1 * kSecond);
    REQUIRE(resting(*f.store, 5));

    f.bridge->push_event(order(5, PC_ORD_CANCELED, 0));
    f.drain(10 * kSecond);
    CHECK(f.store->open_order_count() == 0);
    CHECK(f.store->history_count() == 1);

    push_snapshot(*f.bridge, {5});
    f.drain(10 * kSecond + kSecond / 3);
    CHECK(f.store->open_order_count() == 0);
}

TEST_CASE("a snapshot split across two frames is never shown half built") {
    Fixture f;
    push_snapshot(*f.bridge, {1, 2});
    f.drain(1 * kSecond);
    REQUIRE(f.store->open_order_count() == 2);

    f.bridge->push_event(order(1, PC_ORD_OPEN, PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN));
    f.bridge->push_event(order(2, PC_ORD_OPEN, PC_F_SNAPSHOT));
    f.drain(5 * kSecond);
    CHECK(f.store->open_order_count() == 2);  // still the previous list, whole

    f.bridge->push_event(order(3, PC_ORD_OPEN, PC_F_SNAPSHOT | PC_F_SNAPSHOT_END));
    f.drain(5 * kSecond + 1);
    CHECK(f.store->open_order_count() == 3);
}

TEST_CASE("a history run leaves the resting orders alone") {
    Fixture f;
    push_snapshot(*f.bridge, {1});
    f.drain(1 * kSecond);
    f.bridge->push_event(
        order(9, PC_ORD_FILLED,
              PC_F_SNAPSHOT | PC_F_HISTORICAL | PC_F_SNAPSHOT_BEGIN | PC_F_SNAPSHOT_END));
    f.drain(2 * kSecond);
    CHECK(f.store->open_order_count() == 1);
    CHECK(resting(*f.store, 1));
    CHECK(f.store->history_count() == 1);
}

TEST_CASE("a live update keeps the trigger details only the snapshot carries") {
    Fixture f;
    UiEvent stop = order(4, PC_ORD_OPEN, PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN | PC_F_SNAPSHOT_END);
    stop.u.order_update.is_trigger = 1;
    stop.u.order_update.tpsl = PC_TPSL_SL;
    stop.u.order_update.trigger_px = 4'510'000'000'000;
    stop.u.order_update.reduce_only = 1;
    f.bridge->push_event(stop);
    f.drain(1 * kSecond);

    f.bridge->push_event(order(4, PC_ORD_OPEN, 0, 50'000'000));  // partly filled since
    f.drain(2 * kSecond);
    REQUIRE(f.store->open_order_count() == 1);
    const pc::ui::OrderRow& row = f.store->open_order_at(0);
    CHECK(row.sz == 50'000'000);
    CHECK(row.is_trigger);
    CHECK(row.tpsl == PC_TPSL_SL);
    CHECK(row.trigger_px == 4'510'000'000'000);
    CHECK(row.reduce_only);
}
