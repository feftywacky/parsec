#include "app/engine.hpp"

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <vector>

#include "core/time.hpp"

namespace pc::app {
namespace {

constexpr size_t kPollBatch = 128;
constexpr uint64_t kPollTimeoutNs = 500'000;
constexpr uint64_t kMetaRetryMs = 5'000;

// Account state is pushed over the user socket; these pulls are the safety net that keeps it
// right if a push is missed, and the only source of trigger-order details and buying power.
constexpr uint64_t kAccountPollMs = 4'000;
constexpr uint64_t kSlowPollMs = 60'000;  // fee tier and address budget barely move

constexpr uint32_t kMarketStreams =
    PC_STREAM_BBO | PC_STREAM_L2 | PC_STREAM_TRADES | PC_STREAM_ASSET_CTX;
constexpr const char* kDefaultCoin = "BTC";

// Exponential moving average with alpha 1/8, in microseconds.
uint32_t smooth_us(uint32_t previous, uint64_t sample_us) noexcept {
    const auto sample = static_cast<int64_t>(std::min<uint64_t>(sample_us, INT32_MAX));
    if (previous == 0)
        return static_cast<uint32_t>(sample);
    return static_cast<uint32_t>(previous + (sample - int64_t{previous}) / 8);
}

}  // namespace

Engine::Engine(Config cfg) : config_(std::move(cfg)) {
    if (config_.keystore_path.empty())
        config_.keystore_path = Config::default_keystore_path(config_.mainnet);
}

Engine::~Engine() {
    stop();
}

bool Engine::start() {
    if (running_.exchange(true))
        return false;
    pc_config cfg{};
    cfg.abi_version = PC_ABI_VERSION;
    cfg.mainnet = config_.mainnet;
    cfg.event_queue_capacity = 8192;
    cfg.io_worker_threads = 2;
    // Nothing is unlocked here: the passphrase is asked for by the UI and handed to unlock().
    std::snprintf(cfg.keystore_path, sizeof(cfg.keystore_path), "%s",
                  config_.keystore_path.c_str());
    ffi_ = pc_engine_create(&cfg);
    if (ffi_ == nullptr) {
        running_ = false;
        return false;
    }
    thread_ = std::thread(&Engine::run, this);
    return true;
}

void Engine::stop() {
    if (!running_.exchange(false))
        return;
    if (thread_.joinable())
        thread_.join();
    pc_engine_destroy(ffi_);
    ffi_ = nullptr;
}

void Engine::run() {
    std::vector<pc_event> events(kPollBatch);
    while (running_.load(std::memory_order_relaxed)) {
        const int32_t n = pc_poll(ffi_, events.data(), kPollBatch, kPollTimeoutNs);
        const uint64_t start_ns = monotonic_ns();
        const uint64_t now_ms = unix_ms();
        for (int32_t i = 0; i < n; ++i)
            apply_event(events[static_cast<size_t>(i)], start_ns, now_ms);
        resolve_active_asset();
        drain_ui_commands();
        tick(now_ms);
        if (n > 0) {
            publish();
            batch_events_ = static_cast<uint32_t>(n);
        }
        const uint64_t work_us = (monotonic_ns() - start_ns) / 1000;
        tick_us_ = smooth_us(tick_us_, work_us);
        tick_max_us_ =
            std::max(tick_max_us_, static_cast<uint32_t>(std::min<uint64_t>(work_us, UINT32_MAX)));
    }
}

void Engine::forward(UiEventKind kind, const pc_event& event) noexcept {
    UiEvent ui{};
    ui.kind = kind;
    ui.asset = event.asset;
    ui.exch_time_ms = event.exch_time_ms;
    ui.flags = event.flags;
    switch (kind) {
        case UiEventKind::Fill:
            ui.u.fill = event.u.fill;
            break;
        case UiEventKind::OrderAck:
            ui.u.ack = event.u.ack;
            break;
        case UiEventKind::OrderUpdate:
            ui.u.order_update = event.u.order_update;
            break;
        case UiEventKind::ConnState:
            ui.u.conn = event.u.conn;
            break;
        case UiEventKind::Funding:
            ui.u.funding = event.u.funding;
            break;
        case UiEventKind::Toast:
            break;
    }
    bridge_.push_event(ui);
}

void Engine::apply_event(const pc_event& event, uint64_t now_ns, uint64_t now_ms) noexcept {
    markets_.apply(event, now_ns);
    switch (event.kind) {
        // An account snapshot is a run of positions closed by the account row. It is staged
        // and swapped in whole, so a run split across two polls never shows half a portfolio.
        case PC_EV_POSITION:
            if (event.flags & PC_F_SNAPSHOT_BEGIN)
                staged_positions_.clear();
            staged_positions_.apply(event.asset, event.u.position);
            break;
        case PC_EV_ACCOUNT:
            if (event.flags & PC_F_SNAPSHOT_BEGIN)
                staged_positions_.clear();
            // The socket pushes this state and the poll pulls it, so the two can arrive out
            // of order. The one the venue stamped later wins: a pull answered just after a
            // fill must not put the position back the way it was.
            if (event.exch_time_ms < account_time_ms_)
                break;
            account_time_ms_ = event.exch_time_ms;
            positions_ = staged_positions_;
            account_ = event.u.account;
            account_valid_ = true;
            if (!history_fetched_) {
                history_fetched_ = true;
                pc_fetch(ffi_, PC_FETCH_USER_FILLS, nullptr, 0);
                pc_fetch(ffi_, PC_FETCH_USER_FUNDING, nullptr, 0);
                pc_fetch(ffi_, PC_FETCH_HISTORICAL_ORDERS, nullptr, 0);
                last_account_poll_ms_ = 0;  // pull fees, limits and open orders right away
            }
            break;
        case PC_EV_SPOT_BALANCE:
            spot_ = event.u.spot;
            spot_valid_ = true;
            break;
        case PC_EV_ASSET_DATA:
            asset_data_ = event.u.asset_data;
            asset_data_asset_ = event.asset;
            break;
        case PC_EV_FEE_RATES:
            fee_rates_ = event.u.fee_rates;
            fee_rates_valid_ = true;
            break;
        case PC_EV_RATE:
            if (event.u.rate.remaining >= 0) {
                rate_budget_remaining_ = event.u.rate.remaining;
            } else if (now_ms - last_rate_toast_ms_ >= 10'000) {
                // A 429. The request is retried by the network layer; say so, but not per retry.
                last_rate_toast_ms_ = now_ms;
                bridge_.toast("rate limited by the venue -- retrying", 1);
            }
            break;
        case PC_EV_ORDER_ACK:
            forward(UiEventKind::OrderAck, event);
            break;
        case PC_EV_ORDER_UPDATE:
            forward(UiEventKind::OrderUpdate, event);
            break;
        case PC_EV_FILL:
            forward(UiEventKind::Fill, event);
            break;
        case PC_EV_FUNDING:
            forward(UiEventKind::Funding, event);
            break;
        case PC_EV_CONN:
            on_connection(event.u.conn);
            forward(UiEventKind::ConnState, event);
            break;
        case PC_EV_ERROR:
            on_error(event);
            break;
        default:
            break;
    }
}

void Engine::on_connection(const pc_conn& conn) noexcept {
    const bool connected = conn.state == PC_CONN_CONNECTED;
    if (conn.socket == PC_SOCK_MARKET) {
        if (conn.rtt_us != 0)
            market_rtt_us_ = conn.rtt_us;
        if (connected && !market_connected_ && market_was_connected_) {
            // Reconnected. The network layer replays the subscriptions itself; what is
            // missing is the candle history for the outage. Refill the chart on screen and
            // let go of the other intervals, which refill when they are next opened.
            for (uint8_t iv = PC_IV_FIRST_VENUE; iv < PC_IV_COUNT; ++iv) {
                if ((subscribed_intervals_ & (1u << iv)) == 0)
                    continue;
                if (iv == active_interval_) {
                    pc_fetch(ffi_, PC_FETCH_CANDLE_SNAPSHOT, active_coin_, iv);
                } else {
                    pc_unsubscribe(ffi_, active_coin_, PC_STREAM_CANDLE, iv, -1, 0);
                    subscribed_intervals_ &= ~(1u << iv);
                }
            }
        }
        market_connected_ = connected;
        market_was_connected_ |= connected;
    } else {
        if (conn.rtt_us != 0)
            user_rtt_us_ = conn.rtt_us;
        // Order history is only pushed live, so an outage leaves a hole in it.
        if (connected && !user_connected_ && history_fetched_)
            pc_fetch(ffi_, PC_FETCH_HISTORICAL_ORDERS, nullptr, 0);
        user_connected_ = connected;
    }
}

void Engine::on_error(const pc_event& event) noexcept {
    const pc_error& error = event.u.error;
    if (error.code == 0) {
        // An account setting went through (leverage, margin mode). The venue's trade limits
        // changed with it, so read them now instead of at the next poll.
        if (active_coin_[0] != '\0' && pc_auth_status(ffi_) == PC_AUTH_UNLOCKED)
            pc_fetch(ffi_, PC_FETCH_ACTIVE_ASSET_DATA, active_coin_, 0);
        return;
    }
    if (error.code < 0)
        std::fprintf(stderr, "parsec: %s\n", error.msg);
    bridge_.toast(error.msg, error.code < 0 ? 2 : 1);
}

void Engine::drain_ui_commands() noexcept {
    UiCommand cmd{};
    while (bridge_.try_pop_command(cmd)) {
        const uint64_t now_ns = monotonic_ns();
        if (cmd.enqueue_mono_ns != 0 && now_ns > cmd.enqueue_mono_ns)
            cmd_us_ = smooth_us(cmd_us_, (now_ns - cmd.enqueue_mono_ns) / 1000);
        switch (cmd.kind) {
            case UiCommandKind::PlaceOrder:
                if (pc_place_order(ffi_, &cmd.order) == 0)
                    bridge_.toast("order rejected before submission", 2);
                break;
            case UiCommandKind::CancelOrder:
                pc_cancel_order(ffi_, cmd.asset, cmd.oid);
                break;
            case UiCommandKind::CancelAll:
                pc_cancel_all(ffi_);
                break;
            case UiCommandKind::SetLeverage:
                pc_set_leverage(ffi_, cmd.asset, cmd.is_cross, cmd.leverage);
                break;
            case UiCommandKind::SetInterval:
                if (cmd.asset == active_asset() && cmd.interval < PC_IV_COUNT) {
                    active_interval_ = cmd.interval;
                    subscribe_interval(cmd.interval);
                }
                break;
            case UiCommandKind::SetBookAggregation:
                set_book_aggregation(cmd.n_sig_figs, cmd.mantissa);
                break;
            case UiCommandKind::SetActiveAsset:
                select_asset(cmd.asset, cmd.interval < PC_IV_COUNT ? cmd.interval : PC_IV_1M);
                break;
        }
    }
}

void Engine::tick(uint64_t now_ms) noexcept {
    // The market list is what everything else hangs off; keep asking until it loads.
    if (pc_asset_count(ffi_) <= 0 && now_ms - last_meta_fetch_ms_ >= kMetaRetryMs) {
        last_meta_fetch_ms_ = now_ms;
        pc_fetch(ffi_, PC_FETCH_META, nullptr, 0);
    }

    if (now_ms - last_account_poll_ms_ >= kAccountPollMs) {
        last_account_poll_ms_ = now_ms;
        if (pc_auth_status(ffi_) == PC_AUTH_UNLOCKED) {
            pc_fetch(ffi_, PC_FETCH_CLEARINGHOUSE_STATE, nullptr, 0);
            pc_fetch(ffi_, PC_FETCH_OPEN_ORDERS, nullptr, 0);
            pc_fetch(ffi_, PC_FETCH_SPOT_STATE, nullptr, 0);
            if (active_coin_[0] != '\0')
                pc_fetch(ffi_, PC_FETCH_ACTIVE_ASSET_DATA, active_coin_, 0);
            if (now_ms - last_slow_poll_ms_ >= kSlowPollMs) {
                last_slow_poll_ms_ = now_ms;
                pc_fetch(ffi_, PC_FETCH_USER_FEES, nullptr, 0);
                pc_fetch(ffi_, PC_FETCH_USER_RATE_LIMIT, nullptr, 0);
            }
        }
    }

    DiagnosticsSnapshot diagnostics{};
    diagnostics.market_rtt_us = market_rtt_us_;
    diagnostics.user_rtt_us = user_rtt_us_;
    diagnostics.engine_tick_us = tick_us_;
    diagnostics.engine_tick_max_us = tick_max_us_;
    diagnostics.engine_batch_events = batch_events_;
    diagnostics.engine_cmd_us = cmd_us_;
    diagnostics.publish_mono_ns = monotonic_ns();
    diagnostics.rate_budget_remaining = rate_budget_remaining_;
    bridge_.publish_diagnostics(diagnostics);
    tick_max_us_ = 0;
}

void Engine::publish() noexcept {
    const uint32_t asset = active_asset();
    InstrumentSnapshot instrument{};
    if (asset != PC_ASSET_NONE)
        markets_.snapshot(asset, instrument);
    bridge_.publish_instrument(instrument);

    PortfolioSnapshot portfolio{};
    portfolio.account = account_;
    portfolio.account_valid = account_valid_;
    portfolio.spot = spot_;
    portfolio.spot_valid = spot_valid_;
    portfolio.fee_rates = fee_rates_;
    portfolio.fee_rates_valid = fee_rates_valid_;
    if (asset != PC_ASSET_NONE && asset_data_asset_ == asset) {
        portfolio.asset_data = asset_data_;
        portfolio.asset_data_asset = asset;
        portfolio.asset_data_valid = true;
    }
    for (uint32_t a = 0; a < portfolio::PositionBook::kMaxAssets &&
                         portfolio.position_count < PortfolioSnapshot::kMaxPositions;
         ++a) {
        if (const portfolio::Position* position = positions_.find(a))
            portfolio.positions[portfolio.position_count++] = *position;
    }
    bridge_.publish_portfolio(portfolio);
}

bool Engine::asset_option(uint32_t asset, AssetOption& out) const noexcept {
    uint8_t only_isolated{}, is_delisted{};
    if (pc_asset_info(ffi_, asset, out.name, sizeof(out.name), &out.sz_decimals, &out.max_leverage,
                      &only_isolated, &is_delisted) < 0 ||
        out.name[0] == '\0')
        return false;
    out.asset = asset;
    out.only_isolated = only_isolated != 0;
    out.is_delisted = is_delisted != 0;
    return true;
}

// Once the market list has loaded: publishes it and opens the default instrument.
void Engine::resolve_active_asset() noexcept {
    if (universe_published_)
        return;
    const int32_t count = pc_asset_count(ffi_);
    if (count <= 0)
        return;
    AssetUniverseSnapshot universe{};
    uint32_t initial = PC_ASSET_NONE;
    for (int32_t i = 0; i < count && universe.count < universe.kMaxAssets; ++i) {
        AssetOption option{};
        if (!asset_option(static_cast<uint32_t>(i), option))
            continue;
        universe.assets[universe.count++] = option;
        const bool is_default = std::strcmp(option.name, kDefaultCoin) == 0;
        if (!option.is_delisted && (initial == PC_ASSET_NONE || is_default))
            initial = option.asset;
    }
    bridge_.publish_universe(universe);
    universe_published_ = true;
    if (active_asset() == PC_ASSET_NONE)
        select_asset(initial, PC_IV_1M);
}

void Engine::select_asset(uint32_t asset, uint8_t interval) noexcept {
    AssetOption option{};
    if (asset == PC_ASSET_NONE || interval >= PC_IV_COUNT || !asset_option(asset, option))
        return;
    const uint32_t previous = active_asset();
    if (previous != asset) {
        if (previous != PC_ASSET_NONE) {
            pc_unsubscribe(ffi_, active_coin_, kMarketStreams, 0, book_n_sig_figs_, book_mantissa_);
            for (uint8_t iv = PC_IV_FIRST_VENUE; iv < PC_IV_COUNT; ++iv) {
                if (subscribed_intervals_ & (1u << iv))
                    pc_unsubscribe(ffi_, active_coin_, PC_STREAM_CANDLE, iv, -1, 0);
            }
            markets_.reset(previous);
        }
        std::snprintf(active_coin_, sizeof(active_coin_), "%s", option.name);
        subscribed_intervals_ = 0;
        active_asset_.store(asset, std::memory_order_relaxed);
        asset_data_asset_ = PC_ASSET_NONE;
        // Blank the UI's instrument now so it never pairs the new asset with the old book.
        bridge_.publish_instrument(InstrumentSnapshot{});
        pc_subscribe(ffi_, active_coin_, kMarketStreams, 0, book_n_sig_figs_, book_mantissa_);
        if (account_valid_)
            pc_fetch(ffi_, PC_FETCH_ACTIVE_ASSET_DATA, active_coin_, 0);
    }
    active_interval_ = interval;
    subscribe_interval(interval);
}

// Opens the candle stream for a venue interval and pulls its history, once per asset.
// Sub-minute intervals need neither: they are folded from the trade stream.
void Engine::subscribe_interval(uint8_t interval) noexcept {
    if (interval < PC_IV_FIRST_VENUE || interval >= PC_IV_COUNT || active_coin_[0] == '\0' ||
        (subscribed_intervals_ & (1u << interval)) != 0)
        return;
    subscribed_intervals_ |= 1u << interval;
    pc_subscribe(ffi_, active_coin_, PC_STREAM_CANDLE, interval, -1, 0);
    pc_fetch(ffi_, PC_FETCH_CANDLE_SNAPSHOT, active_coin_, interval);
}

void Engine::set_book_aggregation(int8_t n_sig_figs, uint8_t mantissa) noexcept {
    if (n_sig_figs == book_n_sig_figs_ && mantissa == book_mantissa_)
        return;
    const uint32_t asset = active_asset();
    if (asset != PC_ASSET_NONE) {
        // The venue matches an unsubscribe on the aggregation it was subscribed with.
        pc_unsubscribe(ffi_, active_coin_, PC_STREAM_L2, 0, book_n_sig_figs_, book_mantissa_);
        markets_.reset_book(asset);
        pc_subscribe(ffi_, active_coin_, PC_STREAM_L2, 0, n_sig_figs, mantissa);
    }
    book_n_sig_figs_ = n_sig_figs;
    book_mantissa_ = mantissa;
}

}  // namespace pc::app
