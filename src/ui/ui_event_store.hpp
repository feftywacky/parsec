#pragma once
// Account history as the UI shows it, built from the engine's event ring: fills, funding,
// resting orders, order history and notices. UI thread only.
//
// The same history reaches the client several times over -- the live stream, the socket's
// replay on every reconnect, and the REST backfill -- so fills and funding are de-duplicated
// exactly and kept in venue-time order, whatever order they arrive in.
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <unordered_set>
#include <vector>

#include "app/ui_bridge.hpp"
#include "core/time.hpp"
#include "core/units.hpp"
#include "parsec/parsec.h"
#include "portfolio/pnl.hpp"

namespace pc::ui {

struct FillRow {
    uint32_t asset{PC_ASSET_NONE};
    uint64_t time_ms{};
    uint8_t dir{};  // PC_DIR_*: what the fill did to the position
    uint64_t oid{}, tid{};
    Px px{};
    Qty qty{};
    Usd fee{};  // already includes any builder fee
    Usd closed_pnl{};
    bool is_buy{};
    bool is_taker{};
};

struct OrderRow {
    uint32_t asset{PC_ASSET_NONE};
    uint64_t oid{};
    uint16_t status{};  // PC_ORD_*
    Px px{};
    Qty sz{}, orig_sz{};
    // Where a trigger order rests. `px` is the limit it becomes when it fires, which for a
    // market trigger is deliberately far from the market. 0 when unknown.
    Px trigger_px{};
    bool is_trigger{};
    uint8_t tpsl{};  // PC_TPSL_*
    bool is_market_trigger{};
    uint64_t time_ms{};  // 0 when the source carried none
    bool is_buy{};
    bool reduce_only{};
    char err[PC_ERR_LEN]{};  // why the venue refused it, for rejections
};

// One hourly funding payment. `usdc` is negative when paid; `szi` is the position size then.
struct FundingRow {
    uint32_t asset{PC_ASSET_NONE};
    uint64_t time_ms{};
    Usd usdc{};
    Qty szi{};
    int64_t rate_1e8{};
    uint32_t n_samples{};
};

struct ToastRow {
    char text[128]{};
    uint8_t severity{};  // 0 info, 1 warning, 2 error
};

// Net of fees, over the fills held.
struct RealizedRow {
    Usd pnl{};
    Usd fees{};
    uint32_t fills{};
};

// Rows in venue-time order with exact de-duplication, holding the newest `capacity`.
template <class Row>
class TimeLog {
public:
    explicit TimeLog(size_t capacity) : capacity_(capacity) {}

    // False if `key` has been seen before (0: never de-duplicated) or the log is full of
    // newer rows.
    bool insert(const Row& row, uint64_t key) {
        if (key != 0 && !seen_.insert(key).second)
            return false;
        auto index =
            std::upper_bound(rows_.begin(), rows_.end(), row,
                             [](const Row& a, const Row& b) { return a.time_ms < b.time_ms; }) -
            rows_.begin();
        if (rows_.size() == capacity_) {
            if (index == 0)
                return false;
            rows_.erase(rows_.begin());
            --index;
        }
        rows_.insert(rows_.begin() + index, row);
        return true;
    }
    [[nodiscard]] size_t size() const noexcept { return rows_.size(); }
    // 0 is the most recent.
    [[nodiscard]] const Row& newest(size_t i) const noexcept { return rows_[rows_.size() - 1 - i]; }

private:
    size_t capacity_;
    std::vector<Row> rows_{};
    std::unordered_set<uint64_t> seen_{};
};

class UiEventStore {
public:
    static constexpr size_t kMaxToasts = 64;
    static constexpr size_t kMaxFills = 2000;  // what the venue's fill history returns
    static constexpr size_t kMaxFunding = 2000;
    static constexpr size_t kMaxOpenOrders = 256;
    static constexpr size_t kMaxHistory = 512;

    // Files everything the engine has queued. Called once at the top of each frame. `now_ns`
    // is the monotonic clock, passed in so tests can set it.
    void drain(app::UiBridge& bridge, uint64_t now_ns = monotonic_ns());
    // A notice raised by the UI itself, e.g. a command that could not be queued.
    void note_local(const char* text, uint8_t severity) noexcept;

    // Null until that socket has reported its state.
    [[nodiscard]] const pc_conn* market_conn() const noexcept {
        return has_conn_[PC_SOCK_MARKET] ? &conn_[PC_SOCK_MARKET] : nullptr;
    }
    [[nodiscard]] const pc_conn* user_conn() const noexcept {
        return has_conn_[PC_SOCK_USER] ? &conn_[PC_SOCK_USER] : nullptr;
    }

    // Toasts, oldest first. toasts_pushed() never saturates, so it can mark "seen up to".
    [[nodiscard]] uint64_t toasts_pushed() const noexcept { return toast_head_; }
    [[nodiscard]] size_t toast_count() const noexcept { return toast_count_; }
    [[nodiscard]] const ToastRow& toast_at(size_t i) const noexcept {
        return toasts_[static_cast<size_t>((toast_head_ - toast_count_ + i) % kMaxToasts)];
    }

    // Fills, funding and order history are read newest first.
    [[nodiscard]] size_t fill_count() const noexcept { return fills_.size(); }
    [[nodiscard]] const FillRow& fill_at(size_t i) const noexcept { return fills_.newest(i); }
    [[nodiscard]] const RealizedRow& realized_total() const noexcept { return realized_total_; }
    // Realized P&L of the position now open in `asset` (signed size `szi`): only the fills
    // since it opened from flat or flipped. See portfolio::realized_since_open.
    [[nodiscard]] portfolio::PositionRealized position_realized(uint32_t asset, Qty szi) const;

    [[nodiscard]] size_t funding_count() const noexcept { return funding_.size(); }
    [[nodiscard]] const FundingRow& funding_at(size_t i) const noexcept {
        return funding_.newest(i);
    }
    // Net funding over the rows held, signed like FundingRow::usdc.
    [[nodiscard]] Usd funding_total() const noexcept { return funding_total_; }

    [[nodiscard]] size_t open_order_count() const noexcept { return open_order_count_; }
    [[nodiscard]] const OrderRow& open_order_at(size_t i) const noexcept { return open_orders_[i]; }

    [[nodiscard]] size_t history_count() const noexcept { return history_count_; }
    [[nodiscard]] const OrderRow& history_at(size_t i) const noexcept {
        return history_[(history_head_ - 1 - i + kMaxHistory) % kMaxHistory];
    }

private:
    void on_fill(const app::UiEvent& ev);
    void on_funding(const app::UiEvent& ev);
    void on_ack(const app::UiEvent& ev) noexcept;
    void on_order_update(const app::UiEvent& ev) noexcept;
    bool merge_into_pending_rejection(const OrderRow& update) noexcept;
    void push_history(const OrderRow& row) noexcept;
    void upsert_open(const OrderRow& row) noexcept;
    void remove_open(uint64_t oid) noexcept;
    void note_live(const OrderRow& row, bool open) noexcept;
    void commit_snapshot() noexcept;

    bool has_conn_[2]{};
    pc_conn conn_[2]{};

    std::array<ToastRow, kMaxToasts> toasts_{};
    uint64_t toast_head_{};
    size_t toast_count_{};

    TimeLog<FillRow> fills_{kMaxFills};
    RealizedRow realized_total_{};
    TimeLog<FundingRow> funding_{kMaxFunding};
    Usd funding_total_{};

    // Rebuilt from each open-orders snapshot rather than only patched by the live stream, so
    // a missed terminal update cannot strand a dead order here. A snapshot is staged and
    // swapped in whole, and it is a moment old by the time it lands: what the live stream
    // said in that moment is newer, and is applied over it (kLiveGraceNs).
    static constexpr uint64_t kLiveGraceNs = 2'000'000'000;
    static constexpr size_t kMaxLive = 64;
    struct LiveChange {
        uint64_t at_ns{};  // 0: unused
        bool open{};       // false: the order stopped resting
        OrderRow row{};
    };
    std::array<OrderRow, kMaxOpenOrders> open_orders_{};
    size_t open_order_count_{};
    std::array<OrderRow, kMaxOpenOrders> staged_{};
    size_t staged_count_{};
    std::array<LiveChange, kMaxLive> live_{};
    size_t live_head_{};
    uint64_t now_ns_{};

    std::array<OrderRow, kMaxHistory> history_{};
    size_t history_head_{};
    size_t history_count_{};
};

UiEventStore& event_store() noexcept;

}  // namespace pc::ui
