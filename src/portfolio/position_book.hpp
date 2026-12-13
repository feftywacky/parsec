#pragma once
#include <array>
#include <cstdint>

#include "parsec/parsec.h"
namespace pc::portfolio {

struct Position {
    bool active{};
    // Carried by the row itself: the UI is handed a compacted list, not this table.
    uint32_t asset{PC_ASSET_NONE};
    pc_position value{};
};

// A fixed table keyed by asset index: no allocation or hashing on the event path.
class PositionBook {
public:
    static constexpr size_t kMaxAssets = 512;

    void apply(uint32_t asset, const pc_position& p) noexcept {
        if (asset < kMaxAssets)
            values_[asset] = {true, asset, p};
    }
    const Position* find(uint32_t asset) const noexcept {
        return asset < kMaxAssets && values_[asset].active ? &values_[asset] : nullptr;
    }
    void clear() noexcept { values_ = {}; }

private:
    std::array<Position, kMaxAssets> values_{};
};

}  // namespace pc::portfolio
