#include <imgui.h>

#include <cstdio>
#include <ctime>

#include "md/trade_tape.hpp"
#include "ui/app_window.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {

void draw_trades(PanelContext& ctx) {
    static pc_trade trades[md::TradeTape::kCapacity];
    const size_t n = ctx.market != nullptr && ctx.instrument.valid()
                         ? ctx.market->trades.copy_recent(trades, md::TradeTape::kCapacity)
                         : 0;
    if (ImGui::Begin(kWindowTrades)) {
        if (n == 0) {
            ImGui::TextDisabled(ctx.instrument.valid() ? "no trades yet"
                                                       : "waiting for market data...");
        } else if (begin_table("##trades", {"Price", "Size", "Time"})) {
            for_visible_rows(n, [&](size_t i) {
                const pc_trade& trade = trades[i];  // newest first
                char buf[32];
                cell(format_px(trade.px, ctx.sz_decimals, buf, sizeof(buf)),
                     trade.is_buy ? &kColorBid : &kColorAsk);
                cell(format_qty(trade.sz, ctx.sz_decimals, buf, sizeof(buf)), &kColorTextMuted);
                const auto seconds = static_cast<std::time_t>(trade.time_ms / 1000);
                std::tm local{};
                localtime_r(&seconds, &local);
                std::snprintf(buf, sizeof(buf), "%02d:%02d:%02d", local.tm_hour, local.tm_min,
                              local.tm_sec);
                cell(buf, &kColorTextMuted);
            });
            ImGui::EndTable();
        }
    }
    ImGui::End();
}

}  // namespace pc::ui
