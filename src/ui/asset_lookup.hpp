#pragma once
// What a table row needs to print itself, looked up from the asset index it carries. Rows are
// formatted at their own asset's precision, never the selected instrument's.
#include <cstdint>

#include "app/ui_bridge.hpp"
#include "parsec/parsec.h"

namespace pc::ui {

struct AssetLabel {
    const char* coin{"--"};
    uint8_t sz_decimals{};
    uint32_t max_leverage{};
    bool resolved{};
};

// `fallback_sz_decimals` is used when the asset is not in the universe.
inline AssetLabel lookup_asset(const app::AssetUniverseSnapshot& universe, uint32_t asset,
                               uint8_t fallback_sz_decimals = 0) noexcept {
    for (uint32_t i = 0; i < universe.count; ++i) {
        const app::AssetOption& option = universe.assets[i];
        if (option.asset == asset)
            return {option.name, option.sz_decimals, option.max_leverage, true};
    }
    return {"--", fallback_sz_decimals, 0, false};
}

}  // namespace pc::ui
