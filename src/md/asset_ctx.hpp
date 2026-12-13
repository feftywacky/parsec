#pragma once
// Mark, oracle, funding and the 24h statistics for one asset (`activeAssetCtx`).
#include <cstdint>
#include <type_traits>

#include "core/units.hpp"
#include "parsec/parsec.h"

namespace pc::md {

class AssetCtx {
public:
    void apply(const pc_asset_ctx& update, uint64_t exch_time_ms, uint64_t recv_time_ns) noexcept {
        value = update;
        exch_time_ms_ = exch_time_ms;
        recv_time_ns_ = recv_time_ns;
    }

    [[nodiscard]] Px mark_px() const noexcept { return value.mark; }
    [[nodiscard]] Px oracle_px() const noexcept { return value.oracle; }
    [[nodiscard]] Px prev_day_px() const noexcept { return value.prev_day; }
    [[nodiscard]] Usd day_notional_volume() const noexcept { return value.day_ntl_vlm; }
    [[nodiscard]] Usd open_interest() const noexcept { return value.open_interest; }
    [[nodiscard]] int64_t funding_rate_1e8() const noexcept { return value.funding_1e8; }
    [[nodiscard]] uint64_t exch_time_ms() const noexcept { return exch_time_ms_; }
    [[nodiscard]] uint64_t recv_time_ns() const noexcept { return recv_time_ns_; }

    pc_asset_ctx value{};

private:
    uint64_t exch_time_ms_{};
    uint64_t recv_time_ns_{};
};
static_assert(std::is_trivially_copyable_v<AssetCtx>);

}  // namespace pc::md
