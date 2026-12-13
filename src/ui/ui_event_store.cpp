#include "ui/ui_event_store.hpp"

#include <algorithm>
#include <cstdio>
#include <cstring>

namespace pc::ui {

void UiEventStore::drain(app::UiBridge& bridge, uint64_t now_ns) {
    now_ns_ = now_ns;
    app::UiEvent ev{};
    while (bridge.try_pop_event(ev)) {
        switch (ev.kind) {
            case app::UiEventKind::Fill:
                on_fill(ev);
                break;
            case app::UiEventKind::Funding:
                on_funding(ev);
                break;
            case app::UiEventKind::OrderAck:
                on_ack(ev);
                break;
            case app::UiEventKind::OrderUpdate:
                on_order_update(ev);
                break;
            case app::UiEventKind::Toast:
                note_local(ev.u.toast.text, ev.u.toast.severity);
                break;
            case app::UiEventKind::ConnState:
                if (ev.u.conn.socket <= PC_SOCK_USER) {
                    conn_[ev.u.conn.socket] = ev.u.conn;
                    has_conn_[ev.u.conn.socket] = true;
                }
                break;
        }
    }
}

void UiEventStore::note_local(const char* text, uint8_t severity) noexcept {
    ToastRow& row = toasts_[static_cast<size_t>(toast_head_++ % kMaxToasts)];
    std::snprintf(row.text, sizeof(row.text), "%s", text);
    row.severity = severity;
    toast_count_ = std::min(toast_count_ + 1, kMaxToasts);
}

void UiEventStore::on_fill(const app::UiEvent& ev) {
    const pc_fill& f = ev.u.fill;
    FillRow row{};
    row.asset = ev.asset;
    row.time_ms = ev.exch_time_ms;
    row.dir = f.dir;
    row.oid = f.oid;
    row.tid = f.tid;
    row.px = f.px;
    row.qty = f.qty;
    row.fee = f.fee;
    row.closed_pnl = f.closed_pnl;
    row.is_buy = f.is_buy != 0;
    row.is_taker = f.is_taker != 0;
    if (!fills_.insert(row, f.tid))
        return;
    // Recomputed over what is held, so the total always matches the rows on screen.
    realized_total_ = {};
    for (size_t i = 0; i < fills_.size(); ++i) {
        const FillRow& held = fills_.newest(i);
        realized_total_.pnl += held.closed_pnl - held.fee;
        realized_total_.fees += held.fee;
        ++realized_total_.fills;
    }
}

void UiEventStore::on_funding(const app::UiEvent& ev) {
    FundingRow row{};
    row.asset = ev.asset;
    row.time_ms = ev.exch_time_ms;
    row.usdc = ev.u.funding.usdc;
    row.szi = ev.u.funding.szi;
    row.rate_1e8 = ev.u.funding.rate_1e8;
    row.n_samples = ev.u.funding.n_samples;
    // Funding settles hourly per coin, so (coin, time) identifies a payment. The time is in
    // milliseconds and stays below 2^44 for centuries.
    if (!funding_.insert(row, (uint64_t{ev.asset} + 1) << 44 | ev.exch_time_ms))
        return;
    funding_total_ = 0;
    for (size_t i = 0; i < funding_.size(); ++i)
        funding_total_ += funding_.newest(i).usdc;
}

portfolio::PositionRealized UiEventStore::position_realized(uint32_t asset, Qty szi) const {
    static std::vector<const FillRow*> mine;  // this coin's fills, newest first
    mine.clear();
    for (size_t i = 0; i < fills_.size(); ++i) {
        if (fills_.newest(i).asset == asset)
            mine.push_back(&fills_.newest(i));
    }
    return portfolio::realized_since_open(szi, mine.data(), mine.size());
}

// Acks carry no price, size or side; the order stream is what fills the tables. The one ack
// worth filing on its own is a refusal, because it is the only place the venue says why.
void UiEventStore::on_ack(const app::UiEvent& ev) noexcept {
    const pc_order_ack& ack = ev.u.ack;
    if (ack.status != PC_ACK_ERR)
        return;
    char text[sizeof(ToastRow::text)];
    std::snprintf(text, sizeof(text), "order rejected: %s", ack.err);
    note_local(text, 2);

    OrderRow row{};
    row.asset = ev.asset;
    row.oid = ack.oid;
    row.status = PC_ORD_REJECTED;
    std::snprintf(row.err, sizeof(row.err), "%s", ack.err);
    push_history(row);
}

void UiEventStore::on_order_update(const app::UiEvent& ev) noexcept {
    const pc_order_update& u = ev.u.order_update;
    const bool historical = (ev.flags & PC_F_HISTORICAL) != 0;
    // An open-orders snapshot is the venue's full answer to "what is resting now", so the
    // list is rebuilt from it: staged row by row and swapped in when the run ends. A history
    // run uses the same brackets and must not touch it.
    const bool snapshot = !historical && (ev.flags & PC_F_SNAPSHOT) != 0;
    if (snapshot && (ev.flags & PC_F_SNAPSHOT_BEGIN))
        staged_count_ = 0;
    if (u.oid == 0 && (ev.flags & PC_F_SNAPSHOT)) {
        if (snapshot && (ev.flags & PC_F_SNAPSHOT_END))
            commit_snapshot();  // the marker for an empty snapshot: nothing is resting
        return;
    }

    OrderRow row{};
    row.asset = ev.asset;
    row.time_ms = ev.exch_time_ms;
    row.oid = u.oid;
    row.status = u.status;
    row.px = u.px;
    row.sz = u.sz;
    row.orig_sz = u.orig_sz;
    row.trigger_px = u.trigger_px;
    row.is_trigger = u.is_trigger != 0;
    row.tpsl = u.tpsl;
    row.is_market_trigger = u.is_market_trigger != 0;
    row.is_buy = u.is_buy != 0;
    row.reduce_only = u.reduce_only != 0;

    if (snapshot) {
        if (row.status == PC_ORD_OPEN && staged_count_ < kMaxOpenOrders)
            staged_[staged_count_++] = row;
        if (ev.flags & PC_F_SNAPSHOT_END)
            commit_snapshot();
        return;
    }
    // Only an order the venue calls open is resting; anything else, including a status this
    // client does not know, belongs to history.
    if (row.status == PC_ORD_OPEN && !historical) {
        upsert_open(row);
        note_live(row, true);
        return;
    }
    if (!historical) {
        // A live update carries no trigger or reduce-only fields. Take them from the resting
        // row before it goes, or a fired stop is filed as a plain limit at its slippage bound.
        for (size_t i = 0; i < open_order_count_; ++i) {
            const OrderRow& prior = open_orders_[i];
            if (prior.oid != u.oid)
                continue;
            row.reduce_only = row.reduce_only || prior.reduce_only;
            if (prior.is_trigger && !row.is_trigger) {
                row.trigger_px = prior.trigger_px;
                row.is_trigger = true;
                row.tpsl = prior.tpsl;
                row.is_market_trigger = prior.is_market_trigger;
            }
            break;
        }
        remove_open(u.oid);
        note_live(row, false);
    }
    // A refusal arrives twice: as an ack with the reason but no details, then as an update
    // with the details but no reason. Fold them into one row.
    if (row.status == PC_ORD_REJECTED && merge_into_pending_rejection(row))
        return;
    push_history(row);
}

// The ack's row is the newest one, and only for a moment: the matching update follows in the
// same batch. "Newest row, same asset, no oid, has a reason" is therefore precise enough.
bool UiEventStore::merge_into_pending_rejection(const OrderRow& update) noexcept {
    if (history_count_ == 0)
        return false;
    OrderRow& newest = history_[(history_head_ - 1) % kMaxHistory];
    if (newest.status != PC_ORD_REJECTED || newest.oid != 0 || newest.err[0] == '\0' ||
        newest.asset != update.asset)
        return false;
    char reason[PC_ERR_LEN];
    std::memcpy(reason, newest.err, sizeof(reason));
    newest = update;
    std::memcpy(newest.err, reason, sizeof(newest.err));
    return true;
}

void UiEventStore::push_history(const OrderRow& row) noexcept {
    // The backfill and the live stream overlap. An order reaches each terminal status once,
    // so (oid, status) identifies a row; keep whichever copy says more.
    for (size_t i = 0; row.oid != 0 && i < history_count_; ++i) {
        OrderRow& seen = history_[(history_head_ - 1 - i + kMaxHistory) % kMaxHistory];
        if (seen.oid != row.oid || seen.status != row.status)
            continue;
        if ((seen.time_ms == 0 && row.time_ms != 0) || (!seen.is_trigger && row.is_trigger))
            seen = row;
        return;
    }
    history_[history_head_++ % kMaxHistory] = row;
    history_count_ = std::min(history_count_ + 1, kMaxHistory);
}

void UiEventStore::upsert_open(const OrderRow& row) noexcept {
    for (size_t i = 0; i < open_order_count_; ++i) {
        OrderRow& held = open_orders_[i];
        if (held.oid != row.oid)
            continue;
        // The live stream knows nothing of trigger or reduce-only details, so an update must
        // not erase what the snapshot established.
        OrderRow merged = row;
        merged.reduce_only = held.reduce_only;
        if (held.is_trigger && !row.is_trigger) {
            merged.trigger_px = held.trigger_px;
            merged.is_trigger = true;
            merged.tpsl = held.tpsl;
            merged.is_market_trigger = held.is_market_trigger;
        }
        held = merged;
        return;
    }
    if (open_order_count_ < kMaxOpenOrders)
        open_orders_[open_order_count_++] = row;
}

void UiEventStore::remove_open(uint64_t oid) noexcept {
    for (size_t i = 0; i < open_order_count_; ++i) {
        if (open_orders_[i].oid == oid) {
            open_orders_[i] = open_orders_[--open_order_count_];
            return;
        }
    }
}

void UiEventStore::note_live(const OrderRow& row, bool open) noexcept {
    live_[live_head_++ % kMaxLive] = {now_ns_ != 0 ? now_ns_ : 1, open, row};
}

// Swaps the staged snapshot in, then replays the live changes too recent for it to have
// seen. Without that, an order placed or cancelled while a poll was in flight would vanish
// or come back until the next poll.
void UiEventStore::commit_snapshot() noexcept {
    std::copy_n(staged_.begin(), staged_count_, open_orders_.begin());
    open_order_count_ = staged_count_;
    staged_count_ = 0;
    for (size_t i = 0; i < kMaxLive; ++i) {
        const LiveChange& change = live_[(live_head_ + i) % kMaxLive];  // oldest first
        if (change.at_ns == 0 || now_ns_ - change.at_ns > kLiveGraceNs)
            continue;
        if (change.open)
            upsert_open(change.row);
        else
            remove_open(change.row.oid);
    }
}

UiEventStore& event_store() noexcept {
    static UiEventStore store;
    return store;
}

}  // namespace pc::ui
