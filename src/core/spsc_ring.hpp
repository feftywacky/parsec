#pragma once
#include <array>
#include <atomic>
#include <cstddef>
#include <type_traits>
namespace pc {

// A lock-free ring for one producer thread and one consumer thread, for streams where every
// item matters. It holds Capacity - 1 items, so that head == tail always means empty.
// try_push() returning false is backpressure for the producer to handle: the ring is
// preallocated and never grows.
template <typename T, std::size_t Capacity>
class SpscRing {
    static_assert(Capacity > 1);
    static_assert(std::is_trivially_copyable_v<T>);

public:
    [[nodiscard]] bool try_push(const T& value) noexcept {
        const auto head = head_.load(std::memory_order_relaxed);
        const auto next = increment(head);
        if (next == tail_.load(std::memory_order_acquire))
            return false;
        values_[head] = value;
        head_.store(next, std::memory_order_release);
        return true;
    }
    [[nodiscard]] bool try_pop(T& value) noexcept {
        const auto tail = tail_.load(std::memory_order_relaxed);
        if (tail == head_.load(std::memory_order_acquire))
            return false;
        value = values_[tail];
        tail_.store(increment(tail), std::memory_order_release);
        return true;
    }
    [[nodiscard]] bool empty() const noexcept {
        return head_.load(std::memory_order_acquire) == tail_.load(std::memory_order_acquire);
    }

private:
    static constexpr std::size_t increment(std::size_t i) noexcept { return (i + 1) % Capacity; }
    alignas(128) std::array<T, Capacity> values_{};
    alignas(128) std::atomic<std::size_t> head_{0};
    alignas(128) std::atomic<std::size_t> tail_{0};
};
}  // namespace pc
