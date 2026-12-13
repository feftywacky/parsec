#include <imgui.h>

#include <algorithm>
#include <cstdint>
#include <cstdio>

#include "core/units.hpp"
#include "md/l2_book.hpp"
#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

// Rows per side follow the panel's height, up to what the feed sends, so the ladder fills
// the panel and the spread only moves when the panel is resized.
constexpr int kMaxRows = 20;
constexpr int kMinRows = 3;
static_assert(kMaxRows <= PC_MAX_LEVELS);

// Price-step choices. The venue does the aggregating: the book feed takes a number of
// significant figures (and at five, a mantissa of 2 or 5) and sends 20 levels a side on that
// grid, which is what fills a deep ladder. The first choice is the venue's native tick.
struct Aggregation {
    int8_t sig_figs;
    uint8_t mantissa;
};
constexpr Aggregation kAggregations[] = {{-1, 0}, {5, 0}, {5, 2}, {5, 5}, {4, 0}, {3, 0}, {2, 0}};
constexpr int kAggregationCount = static_cast<int>(std::size(kAggregations));

// The spacing of prices kept to `sig_figs` significant figures around `px`.
Px sig_fig_step(Px px, int sig_figs) noexcept {
    Px step = 1;
    while (step <= px / 10)
        step *= 10;  // the largest power of ten not above px
    for (int i = 1; i < sig_figs && step > 1; ++i)
        step /= 10;
    return step;
}

// The price step a choice gives at `px`. Natively a price has at most five significant
// figures and 6 - szDecimals decimals, except that whole numbers are always allowed; an
// aggregated grid cannot be finer than that.
Px step_for(const Aggregation& choice, Px px, uint8_t sz_decimals) noexcept {
    Px decimals_step = kScale;
    for (int i = 0; i < 6 - std::min<int>(sz_decimals, 6); ++i)
        decimals_step /= 10;
    const Px native = std::min<Px>(kScale, std::max(sig_fig_step(px, 5), decimals_step));
    if (choice.sig_figs <= 0)
        return native;
    return std::max(native, sig_fig_step(px, choice.sig_figs) * std::max<Px>(choice.mantissa, 1));
}

// "1", "0.00005", "1000": the step without trailing zeros.
const char* step_label(Px step, char* out, size_t cap) noexcept {
    int decimals = 8;
    for (Px rest = step; decimals > 0 && rest % 10 == 0; rest /= 10)
        --decimals;
    return format_px_decimals(step, decimals, out, cap);
}

struct Row {
    Px px{};
    Qty sz{};
    Qty cum{};  // size from the spread out to this row
};

}  // namespace

void draw_book(PanelContext& ctx) {
    if (!ImGui::Begin(kWindowOrderBook) || !ctx.instrument.valid()) {
        if (!ctx.instrument.valid())
            ImGui::TextDisabled("waiting for market data...");
        ImGui::End();
        return;
    }
    const md::L2Book& book = ctx.instrument.book;
    Px ref = book.mid();
    if (ref <= 0)
        ref = std::max(book.best_bid(), book.best_ask());
    if (ref <= 0)
        ref = ctx.instrument.ctx.mark_px();

    const int chosen = std::clamp(ctx.view.book_aggregation, 0, kAggregationCount - 1);
    const Px step = step_for(kAggregations[chosen], ref, ctx.sz_decimals);
    char label[32];
    ImGui::SetNextItemWidth(110);
    if (ImGui::BeginCombo("##step", step_label(step, label, sizeof(label)))) {
        Px previous = 0;
        for (int i = 0; i < kAggregationCount; ++i) {
            const Px option = step_for(kAggregations[i], ref, ctx.sz_decimals);
            if (option <= previous)
                continue;  // no coarser than the choice before it on this instrument
            previous = option;
            if (ImGui::Selectable(step_label(option, label, sizeof(label)), option == step) &&
                i != chosen) {
                ctx.view.book_aggregation = i;
                app::UiCommand command{};
                command.kind = app::UiCommandKind::SetBookAggregation;
                command.n_sig_figs = kAggregations[i].sig_figs;
                command.mantissa = kAggregations[i].mantissa;
                send_command(ctx, command);
            }
        }
        ImGui::EndCombo();
    }

    const char* coin = lookup_asset(ctx.universe, ctx.instrument.asset).coin;
    const bool in_usd = ctx.view.book_size_in_usd;
    ImGui::SameLine();
    ImGui::SetNextItemWidth(80);
    if (ImGui::BeginCombo("##unit", in_usd ? "USDC" : coin)) {
        if (ImGui::Selectable("USDC", in_usd))
            ctx.view.book_size_in_usd = true;
        if (ImGui::Selectable(coin, !in_usd))
            ctx.view.book_size_in_usd = false;
        ImGui::EndCombo();
    }

    // Price on the left; size and running total right-aligned, so decimal points line up
    // and a digit more or less moves nothing else.
    ImDrawList* dl = ImGui::GetWindowDrawList();
    const float width = ImGui::GetContentRegionAvail().x;
    const float line = ImGui::GetTextLineHeight();
    const float left = ImGui::GetCursorScreenPos().x;
    const float price_x = left + 4.0F;
    const float size_right = left + width * (in_usd ? 0.60F : 0.56F);
    const float total_right = left + width - 6.0F;
    const auto text_right = [dl](float right, float y, const ImVec4& color, const char* text) {
        dl->AddText(ImVec2(right - text_width(text), y), ImGui::GetColorU32(color), text);
    };
    {
        const float y = ImGui::GetCursorScreenPos().y;
        dl->AddText(ImVec2(price_x, y), ImGui::GetColorU32(kColorTextMuted), "Price");
        std::snprintf(label, sizeof(label), "Size (%s)", in_usd ? "USDC" : coin);
        text_right(size_right, y, kColorTextMuted, label);
        std::snprintf(label, sizeof(label), "Total (%s)", in_usd ? "USDC" : coin);
        text_right(total_right, y, kColorTextMuted, label);
        ImGui::Dummy(ImVec2(width, line));
    }
    ImGui::Separator();

    const ImGuiStyle& style = ImGui::GetStyle();
    const float row_h = line + 6.0F;
    const float spread_h = line + 8.0F;
    // What the two rules and the spread row take, each with the spacing that follows it.
    const float between = spread_h + style.ItemSpacing.y * 3.0F + 2.0F;
    const float ladder_h = ImGui::GetContentRegionAvail().y - between - 2.0F;
    const int rows = std::clamp(static_cast<int>(ladder_h / (row_h * 2.0F)), kMinRows, kMaxRows);

    // Cumulative size from the spread outward. Bars are scaled to the deepest visible row of
    // either side, so a thin side is still legible.
    Row asks[kMaxRows]{}, bids[kMaxRows]{};
    Qty max_cum = 1;
    const auto take = [&max_cum, rows](const pc_level* levels, uint8_t count, Row* out) {
        const int n = std::min<int>(count, rows);
        Qty running = 0;
        for (int i = 0; i < n; ++i) {
            running += levels[i].sz;
            out[i] = {levels[i].px, levels[i].sz, running};
        }
        max_cum = std::max(max_cum, running);
        return n;
    };
    const int n_asks = take(book.asks().data(), book.ask_count(), asks);
    const int n_bids = take(book.bids().data(), book.bid_count(), bids);

    // One row: a depth bar behind the text, and the whole row is a button that sends its
    // price to the ticket. A row with no size is a price on the grid the book has nothing at;
    // it keeps the ladder's height fixed and can still be picked.
    const auto draw_row = [&](const Row& row, bool is_ask) {
        char px[32], size[32], total[32];
        ImGui::PushID(is_ask);
        ImGui::PushID(static_cast<int>(row.px % 1'000'000'007));
        const ImVec2 min = ImGui::GetCursorScreenPos();
        const ImVec2 max(min.x + width, min.y + row_h - 1.0F);
        if (ImGui::InvisibleButton("row", ImVec2(width, row_h))) {
            ctx.view.price_pick_pending = true;
            ctx.view.picked_px = row.px;
        }
        const bool hovered = ImGui::IsItemHovered();
        const float y = min.y + (row_h - 1.0F - line) * 0.5F;
        format_px(row.px, ctx.sz_decimals, px, sizeof(px));
        if (row.sz > 0) {
            const float filled =
                static_cast<float>(static_cast<double>(row.cum) / static_cast<double>(max_cum));
            dl->AddRectFilled(ImVec2(max.x - width * filled, min.y), max,
                              ImGui::GetColorU32(is_ask ? kColorAskMuted : kColorBidMuted));
            if (in_usd) {
                format_usd(notional(row.px, row.sz), size, sizeof(size));
                format_usd(notional(row.px, row.cum), total, sizeof(total));
            } else {
                format_qty(row.sz, ctx.sz_decimals, size, sizeof(size));
                format_qty(row.cum, ctx.sz_decimals, total, sizeof(total));
            }
            text_right(size_right, y, kColorTextPrimary, size);
            text_right(total_right, y, kColorTextMuted, total);
        }
        if (hovered) {
            ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
            dl->AddRectFilled(min, max, IM_COL32(255, 255, 255, 18));
        }
        dl->AddText(ImVec2(price_x, y),
                    ImGui::GetColorU32(row.sz <= 0 ? kColorTextMuted
                                       : is_ask    ? kColorAsk
                                                   : kColorBid),
                    px);
        ImGui::PopID();
        ImGui::PopID();
    };

    // Asks from the farthest down to the best, the spread, then bids from the best down.
    // Rows the book has no level for continue the price grid beyond its last one.
    const Px ask_edge = n_asks > 0 ? asks[n_asks - 1].px : ref / step * step + step;
    const Px bid_edge = n_bids > 0 ? bids[n_bids - 1].px : ref / step * step;
    ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(style.ItemSpacing.x, 0.0F));
    for (int i = rows - 1; i >= 0; --i)
        draw_row(i < n_asks ? asks[i] : Row{ask_edge + step * (i - n_asks + 1), 0, 0}, true);
    ImGui::PopStyleVar();

    ImGui::Separator();
    {
        const ImVec2 min = ImGui::GetCursorScreenPos();
        const float y = min.y + (spread_h - line) * 0.5F;
        if (book.bid_count() > 0 && book.ask_count() > 0) {
            char mid[32], spread[32], pct[32];
            const Px mid_px = book.mid();
            dl->AddText(ImVec2(price_x, y), ImGui::GetColorU32(kColorTextPrimary),
                        format_px(mid_px, ctx.sz_decimals, mid, sizeof(mid)));
            dl->AddText(ImVec2(left + width * 0.30F, y), ImGui::GetColorU32(kColorTextMuted),
                        "Spread");
            text_right(size_right, y, kColorTextMuted,
                       format_px(book.spread(), ctx.sz_decimals, spread, sizeof(spread)));
            const int64_t fraction =
                mid_px > 0
                    ? static_cast<int64_t>(static_cast<__int128>(book.spread()) * kScale / mid_px)
                    : 0;
            text_right(total_right, y, kColorTextMuted, format_pct(fraction, 3, pct, sizeof(pct)));
        } else {
            dl->AddText(ImVec2(price_x, y), ImGui::GetColorU32(kColorTextMuted),
                        "spread unavailable");
        }
        ImGui::Dummy(ImVec2(width, spread_h));
    }
    ImGui::Separator();

    ImGui::PushStyleVar(ImGuiStyleVar_ItemSpacing, ImVec2(style.ItemSpacing.x, 0.0F));
    for (int i = 0; i < rows; ++i)
        draw_row(i < n_bids ? bids[i] : Row{bid_edge - step * (i - n_bids + 1), 0, 0}, false);
    ImGui::PopStyleVar();
    ImGui::End();
}

}  // namespace pc::ui
