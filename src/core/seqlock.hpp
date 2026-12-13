#pragma once
#include <array>
#include <atomic>
#include <cstddef>
#include <type_traits>
namespace pc {

// The latest value of a small snapshot, published by one thread and read by one other without
// locks. There are three buffers and a reader count for each: store() always writes into a
// buffer the reader is not holding, so a read is never torn.
//
// store() cannot spin for long. With a single reader at most one buffer is held at any
// instant, and the published one is skipped too, which always leaves one of the three free.
// A second concurrent reader would need a fourth buffer.
template <typename T>
class SnapshotSlot {
    static_assert(std::is_trivially_copyable_v<T>);
    // For latest-state snapshots of a few kilobytes, copied every frame. Anything larger
    // wants a different scheme, such as md::CandleSeries::copy_recent.
    static_assert(sizeof(T) <= 64 * 1024);

public:
    void store(const T& value) noexcept {
        const auto current = published_.load(std::memory_order_acquire);
        unsigned next = current;
        while (next == current || readers_[next].load(std::memory_order_acquire) != 0) {
            next = (next + 1) % buffers_.size();
        }
        buffers_[next] = value;
        published_.store(next, std::memory_order_release);
    }

    void load(T& out) const noexcept {
        for (;;) {
            const auto index = published_.load(std::memory_order_acquire);
            readers_[index].fetch_add(1, std::memory_order_acquire);
            if (published_.load(std::memory_order_acquire) == index) {
                out = buffers_[index];
                readers_[index].fetch_sub(1, std::memory_order_release);
                return;
            }
            readers_[index].fetch_sub(1, std::memory_order_release);
        }
    }

    [[nodiscard]] T load() const noexcept {
        T out;
        load(out);
        return out;
    }

private:
    static constexpr std::size_t kFalseSharingRange = 128;  // Apple Silicon cache line
    alignas(kFalseSharingRange) std::array<T, 3> buffers_{};
    alignas(kFalseSharingRange) std::atomic<unsigned> published_{0};
    mutable std::array<std::atomic<unsigned>, 3> readers_{};
};
}  // namespace pc
