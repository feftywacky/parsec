#pragma once
// The engine thread: owns the Rust network layer, folds its events into market and account
// state, and publishes snapshots for the UI. Nothing here blocks on the network -- requests
// go out through pc_* calls and their results come back as events.
#include <atomic>
#include <cstdint>
#include <string>
#include <thread>

#include "app/config.hpp"
#include "app/ui_bridge.hpp"
#include "md/market_store.hpp"
#include "parsec/parsec.h"
#include "portfolio/position_book.hpp"

namespace pc::app {

class Engine {
public:
    explicit Engine(Config cfg);
    ~Engine();
    Engine(const Engine&) = delete;
    Engine& operator=(const Engine&) = delete;

    bool start();
    void stop();

    // The rest is safe to call from the UI thread.
    [[nodiscard]] UiBridge& bridge() noexcept { return bridge_; }
    // Candle and trade history for the chart and tape; null until data has arrived.
    [[nodiscard]] const md::AssetMarket* ui_market(uint32_t asset) const noexcept {
        return markets_.find(asset);
    }
    [[nodiscard]] bool mainnet() const noexcept { return config_.mainnet; }
    [[nodiscard]] uint32_t active_asset() const noexcept {
        return active_asset_.load(std::memory_order_relaxed);
    }
    [[nodiscard]] const std::string& keystore_path() const noexcept {
        return config_.keystore_path;
    }

    // PC_AUTH_*. See parsec.h for what each call does to a passphrase buffer.
    [[nodiscard]] int auth_status() const noexcept {
        return ffi_ != nullptr ? pc_auth_status(ffi_) : PC_AUTH_NO_KEYSTORE;
    }
    bool unlock(char* passphrase) noexcept {
        return ffi_ != nullptr && pc_unlock(ffi_, passphrase) == 0;
    }
    bool set_keystore_path(const std::string& path) noexcept {
        return ffi_ != nullptr && pc_set_keystore_path(ffi_, path.c_str()) == 0;
    }
    int reset_accounts() noexcept { return ffi_ != nullptr ? pc_reset_accounts(ffi_) : -1; }
    [[nodiscard]] std::string last_error() const {
        char buffer[256]{};
        if (ffi_ == nullptr || pc_last_error(ffi_, buffer, sizeof(buffer)) < 0)
            return {};
        return buffer;
    }

private:
    void run();
    void apply_event(const pc_event& event, uint64_t now_ns, uint64_t now_ms) noexcept;
    void on_connection(const pc_conn& conn) noexcept;
    void on_error(const pc_event& event) noexcept;
    void drain_ui_commands() noexcept;
    void tick(uint64_t now_ms) noexcept;
    void publish() noexcept;

    bool asset_option(uint32_t asset, AssetOption& out) const noexcept;
    void resolve_active_asset() noexcept;
    void select_asset(uint32_t asset, uint8_t interval) noexcept;
    void subscribe_interval(uint8_t interval) noexcept;
    void set_book_aggregation(int8_t n_sig_figs, uint8_t mantissa) noexcept;
    void forward(UiEventKind kind, const pc_event& event) noexcept;

    Config config_;
    pc_engine* ffi_{};
    std::atomic<bool> running_{false};
    std::thread thread_{};
    UiBridge bridge_{};
    md::MarketStore markets_{};

    // The selected instrument and what is subscribed for it.
    std::atomic<uint32_t> active_asset_{PC_ASSET_NONE};
    char active_coin_[PC_COIN_LEN]{};
    uint8_t active_interval_{PC_IV_1M};
    uint32_t subscribed_intervals_{};  // bit per PC_IV_* with a live venue candle stream
    int8_t book_n_sig_figs_{-1};
    uint8_t book_mantissa_{};
    bool universe_published_{};
    uint64_t last_meta_fetch_ms_{};

    // Account state, always as the venue last reported it.
    portfolio::PositionBook positions_{};
    portfolio::PositionBook staged_positions_{};  // the snapshot run being received
    pc_account account_{};
    uint64_t account_time_ms_{};  // the venue's stamp on the snapshot held
    bool account_valid_{};
    pc_spot spot_{};
    bool spot_valid_{};
    pc_asset_data asset_data_{};
    uint32_t asset_data_asset_{PC_ASSET_NONE};
    pc_fee_rates fee_rates_{};
    bool fee_rates_valid_{};
    int64_t rate_budget_remaining_{-1};
    bool history_fetched_{};
    uint64_t last_account_poll_ms_{};
    uint64_t last_slow_poll_ms_{};
    uint64_t last_rate_toast_ms_{};

    // Connections and loop timings, for the diagnostics readout.
    bool market_connected_{};
    bool market_was_connected_{};
    bool user_connected_{};
    uint32_t market_rtt_us_{};
    uint32_t user_rtt_us_{};
    uint32_t tick_us_{};
    uint32_t tick_max_us_{};
    uint32_t batch_events_{};
    uint32_t cmd_us_{};
};

}  // namespace pc::app
