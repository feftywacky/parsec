#pragma once
// When each market-data feed last updated and how often it usually does, on the local
// monotonic clock (so venue clock skew cannot fake a stall).
//
// The book and bbo feeds only push when something changes, so silence alone is not a fault.
// A feed counts as quiet once it has gone well past its own usual gap; a dead connection is
// the socket layer's job to detect and shows up as the connection badge.
#include <algorithm>
#include <cstdint>
#include <type_traits>

namespace pc::md {

struct FeedClock {
    static constexpr uint64_t kQuietFloorNs = 5'000'000'000;
    static constexpr uint64_t kQuietMultiple = 10;

    uint64_t last_ns{};     // 0 until the first update
    uint32_t cadence_ms{};  // smoothed gap between updates; 0 until two have arrived

    void on_update(uint64_t now_ns) noexcept {
        if (last_ns != 0 && now_ns > last_ns) {
            const uint64_t gap = std::min<uint64_t>((now_ns - last_ns) / 1'000'000, UINT32_MAX);
            const uint64_t smoothed = cadence_ms == 0 ? gap : (uint64_t{cadence_ms} * 7 + gap) / 8;
            cadence_ms = static_cast<uint32_t>(smoothed);
        }
        last_ns = now_ns;
    }

    [[nodiscard]] bool seen() const noexcept { return last_ns != 0; }

    [[nodiscard]] uint32_t age_ms(uint64_t now_ns) const noexcept {
        if (!seen() || now_ns <= last_ns)
            return 0;
        return static_cast<uint32_t>(
            std::min<uint64_t>((now_ns - last_ns) / 1'000'000, UINT32_MAX));
    }

    [[nodiscard]] bool quiet(uint64_t now_ns) const noexcept {
        const uint64_t usual = uint64_t{cadence_ms} * 1'000'000 * kQuietMultiple;
        return seen() && now_ns > last_ns && now_ns - last_ns > std::max(kQuietFloorNs, usual);
    }
};

struct FeedClocks {
    FeedClock book{};
    FeedClock bbo{};
    FeedClock ctx{};
};
static_assert(std::is_trivially_copyable_v<FeedClocks>);

}  // namespace pc::md
