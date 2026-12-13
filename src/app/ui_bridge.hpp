#pragma once
// Everything that crosses between the engine thread and the UI thread, and nothing else.
// State flows engine -> UI as latest-value snapshots (a slow frame skips intermediate values,
// it never queues them) and as an event ring for things that must not be skipped: fills,
// order updates, toasts. Intent flows UI -> engine as commands.
#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <type_traits>

#include "core/seqlock.hpp"
#include "core/spsc_ring.hpp"
#include "core/time.hpp"
#include "md/market_store.hpp"
#include "parsec/parsec.h"
#include "portfolio/position_book.hpp"

namespace pc::app {

using InstrumentSnapshot = md::InstrumentSnapshot;

struct AssetOption {
    uint32_t asset{PC_ASSET_NONE};
    char name[PC_COIN_LEN]{};
    uint8_t sz_decimals{};
    uint32_t max_leverage{};
    bool only_isolated{};  // cross margin is not available on this market
    bool is_delisted{};    // kept so old fills and positions keep their names; not tradable
};

struct AssetUniverseSnapshot {
    static constexpr size_t kMaxAssets = 512;
    uint32_t count{};
    std::array<AssetOption, kMaxAssets> assets{};
};

struct PortfolioSnapshot {
    static constexpr size_t kMaxPositions = 64;
    pc_account account{};
    bool account_valid{};
    pc_spot spot{};
    bool spot_valid{};
    // Per-asset trading limits; valid only while they describe the selected asset.
    uint32_t asset_data_asset{PC_ASSET_NONE};
    pc_asset_data asset_data{};
    bool asset_data_valid{};
    pc_fee_rates fee_rates{};
    bool fee_rates_valid{};
    uint32_t position_count{};
    std::array<portfolio::Position, kMaxPositions> positions{};
};

// Round trips and engine loop timings, all in microseconds unless named otherwise.
struct DiagnosticsSnapshot {
    uint32_t market_rtt_us{};
    uint32_t user_rtt_us{};
    uint32_t engine_tick_us{};      // smoothed work per loop
    uint32_t engine_tick_max_us{};  // worst loop since the previous publish
    uint32_t engine_batch_events{};
    uint32_t engine_cmd_us{};  // smoothed UI-command queueing delay
    uint64_t publish_mono_ns{};
    // The address's remaining action budget at the venue; < 0 until first reported. Shown,
    // never enforced locally: the venue is the one that rations it.
    int64_t rate_budget_remaining{-1};
};

enum class UiEventKind : uint8_t { Fill, OrderAck, OrderUpdate, Toast, ConnState, Funding };

struct UiToast {
    char text[128]{};
    uint8_t severity{};  // 0 info, 1 warning, 2 error
};

struct UiEvent {
    UiEventKind kind{};
    uint32_t asset{PC_ASSET_NONE};
    uint64_t exch_time_ms{};
    uint16_t flags{};  // PC_F_*
    union {
        pc_fill fill;
        pc_order_ack ack;
        pc_order_update order_update;
        pc_conn conn;
        pc_funding funding;
        UiToast toast;
    } u{};
};

enum class UiCommandKind : uint8_t {
    PlaceOrder,
    CancelOrder,
    CancelAll,
    SetLeverage,  // also the margin-mode switch: the venue sets both in one action
    SetInterval,
    SetActiveAsset,
    SetBookAggregation,
};

struct UiCommand {
    UiCommandKind kind{};
    uint32_t asset{PC_ASSET_NONE};
    uint64_t oid{};              // CancelOrder
    uint32_t leverage{};         // SetLeverage
    bool is_cross{};             // SetLeverage
    uint8_t interval{};          // SetInterval / SetActiveAsset, PC_IV_*
    int8_t n_sig_figs{-1};       // SetBookAggregation; <= 0: the venue's native tick
    uint8_t mantissa{};          // SetBookAggregation; 0: none
    pc_order_req order{};        // PlaceOrder
    uint64_t enqueue_mono_ns{};  // stamped by push_command
};

static_assert(std::is_trivially_copyable_v<AssetUniverseSnapshot>);
static_assert(std::is_trivially_copyable_v<PortfolioSnapshot>);
static_assert(std::is_trivially_copyable_v<DiagnosticsSnapshot>);
static_assert(std::is_trivially_copyable_v<UiEvent>);
static_assert(std::is_trivially_copyable_v<UiCommand>);

class UiBridge {
public:
    // --- engine thread ---
    void publish_instrument(const InstrumentSnapshot& s) noexcept { instrument_.store(s); }
    void publish_universe(const AssetUniverseSnapshot& s) noexcept { universe_.store(s); }
    void publish_portfolio(const PortfolioSnapshot& s) noexcept { portfolio_.store(s); }
    void publish_diagnostics(const DiagnosticsSnapshot& s) noexcept { diagnostics_.store(s); }
    // A full ring drops the event and counts it; the UI shows the count.
    bool push_event(const UiEvent& event) noexcept {
        if (events_.try_push(event))
            return true;
        dropped_events_.fetch_add(1, std::memory_order_relaxed);
        return false;
    }
    void toast(const char* text, uint8_t severity) noexcept {
        UiEvent event{};
        event.kind = UiEventKind::Toast;
        event.u.toast.severity = severity;
        std::snprintf(event.u.toast.text, sizeof(event.u.toast.text), "%s", text);
        push_event(event);
    }
    [[nodiscard]] bool try_pop_command(UiCommand& out) noexcept { return commands_.try_pop(out); }

    // --- UI thread ---
    void load_instrument(InstrumentSnapshot& out) const noexcept { instrument_.load(out); }
    void load_universe(AssetUniverseSnapshot& out) const noexcept { universe_.load(out); }
    void load_portfolio(PortfolioSnapshot& out) const noexcept { portfolio_.load(out); }
    void load_diagnostics(DiagnosticsSnapshot& out) const noexcept { diagnostics_.load(out); }
    [[nodiscard]] bool try_pop_event(UiEvent& out) noexcept { return events_.try_pop(out); }
    [[nodiscard]] uint64_t dropped_events() const noexcept {
        return dropped_events_.load(std::memory_order_relaxed);
    }
    [[nodiscard]] bool push_command(const UiCommand& cmd) noexcept {
        UiCommand stamped = cmd;
        stamped.enqueue_mono_ns = monotonic_ns();
        return commands_.try_push(stamped);
    }

private:
    SnapshotSlot<InstrumentSnapshot> instrument_{};
    SnapshotSlot<AssetUniverseSnapshot> universe_{};
    SnapshotSlot<PortfolioSnapshot> portfolio_{};
    SnapshotSlot<DiagnosticsSnapshot> diagnostics_{};
    // Sized for a login burst: the fill and order history arrive thousands of rows at once.
    SpscRing<UiEvent, 16384> events_{};
    SpscRing<UiCommand, 256> commands_{};
    std::atomic<uint64_t> dropped_events_{0};
};

}  // namespace pc::app
