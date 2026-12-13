// The two fixed strips at the top: connections in the menu bar, and the selected market's
// headline figures under it. Every figure sits in a slot of fixed width, so a number that
// gains or loses a digit never moves its neighbours.
#include <imgui.h>

#include <algorithm>
#include <cctype>
#include <cfloat>
#include <cstdint>
#include <cstdio>
#include <cstring>

#include "core/time.hpp"
#include "core/units.hpp"
#include "ui/app_window.hpp"
#include "ui/asset_lookup.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

constexpr float kCoinComboWidth = 150.0F;
constexpr float kPriceFontSize = 20.0F;
constexpr float kMetricGap = 28.0F;

char g_coin_filter[64];
bool g_coin_combo_open;

// The widest price seen for the market on screen, as a string of zeros. Prices within one
// market differ in their digits, almost never in how many there are.
struct {
    uint32_t asset{PC_ASSET_NONE};
    char sample[32]{};
} g_price_slot;

bool contains_ignoring_case(const char* text, const char* needle) noexcept {
    if (*needle == '\0')
        return true;
    for (; *text != '\0'; ++text) {
        const char* a = text;
        const char* b = needle;
        while (*a != '\0' && *b != '\0' &&
               std::tolower(static_cast<unsigned char>(*a)) ==
                   std::tolower(static_cast<unsigned char>(*b))) {
            ++a;
            ++b;
        }
        if (*b == '\0')
            return true;
    }
    return false;
}

// One connection: a dot for its state, its name, and its ping round trip.
void connection(const char* label, const pc_conn* conn, bool healthy, const char* tooltip) {
    char text[24];
    const ImVec4* dot = &kColorTextMuted;
    const ImVec4* tint = &kColorTextMuted;
    if (conn == nullptr) {
        std::snprintf(text, sizeof(text), "--");
    } else if (conn->state != PC_CONN_CONNECTED) {
        dot = tint = conn->state == PC_CONN_RECONNECTING ? &kColorWarning : &kColorAsk;
        std::snprintf(text, sizeof(text), conn->state == PC_CONN_RECONNECTING ? "retry" : "down");
    } else {
        dot = healthy ? &kColorBid : &kColorWarning;
        if (conn->rtt_us == 0) {
            std::snprintf(text, sizeof(text), "--");
        } else {
            tint = conn->rtt_us > 250'000 ? &kColorWarning : &kColorTextPrimary;
            std::snprintf(text, sizeof(text), "%u ms", (conn->rtt_us + 500) / 1000);
        }
    }
    ImGui::BeginGroup();
    status_dot(*dot);
    ImGui::SameLine(0.0F, 6.0F);
    ImGui::TextColored(kColorTextMuted, "%s", label);
    ImGui::SameLine(0.0F, 6.0F);
    slot_text(text_width("0000 ms"), *tint, text, 1.0F);
    ImGui::EndGroup();
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip("%s", tooltip);
}

// What signing in needs next, as a button at the right end of the bar. It is the way back
// to a dialog that was put off with "Later".
void account_button(PanelContext& ctx) {
    const char* label = nullptr;
    switch (ctx.auth) {
        case PC_AUTH_NO_KEYSTORE:
            label = "Connect account";
            break;
        case PC_AUTH_LOCKED:
        case PC_AUTH_FAILED:
            label = "Unlock account";
            break;
        case PC_AUTH_EXPIRED:
            label = "Agent expired";
            break;
        default:
            return;  // unlocking or unlocked: nothing to ask for
    }
    const ImGuiStyle& style = ImGui::GetStyle();
    const float width = text_width(label) + style.FramePadding.x * 2.0F;
    ImGui::SetCursorPosX(ImGui::GetWindowWidth() - width - style.ItemSpacing.x);
    if (ImGui::SmallButton(label))
        ctx.view.account_dialog_requested = true;
}

void coin_picker(PanelContext& ctx) {
    const uint32_t selected = ctx.view.active_asset;
    ImGui::SetNextItemWidth(kCoinComboWidth);
    const bool open = ImGui::BeginCombo("##coin", lookup_asset(ctx.universe, selected).coin);
    const bool just_opened = open && !g_coin_combo_open;
    g_coin_combo_open = open;
    if (!open)
        return;
    if (just_opened) {
        g_coin_filter[0] = '\0';
        ImGui::SetKeyboardFocusHere();
    }
    ImGui::SetNextItemWidth(-FLT_MIN);
    ImGui::InputTextWithHint("##search", "Search...", g_coin_filter, sizeof(g_coin_filter));
    bool any = false;
    for (uint32_t i = 0; i < ctx.universe.count; ++i) {
        const app::AssetOption& option = ctx.universe.assets[i];
        // Delisted markets stay in the universe so old fills keep their names, but there is
        // nothing to trade on them.
        if ((option.is_delisted && option.asset != selected) ||
            !contains_ignoring_case(option.name, g_coin_filter))
            continue;
        any = true;
        if (ImGui::Selectable(option.name, option.asset == selected) && option.asset != selected) {
            app::UiCommand command{};
            command.kind = app::UiCommandKind::SetActiveAsset;
            command.asset = option.asset;
            command.interval = ctx.view.interval;
            send_command(ctx, command);
        }
        if (option.asset == selected)
            ImGui::SetItemDefaultFocus();
    }
    if (!any)
        ImGui::TextDisabled("No matching markets");
    ImGui::EndCombo();
}

// `price` with every digit turned to a zero and one more in front: room for the price as it
// is and for it to gain a digit. Kept at its widest while the market stays the same.
const char* price_sample(uint32_t asset, const char* price) noexcept {
    char now[32];
    size_t n = 0;
    now[n++] = '0';
    for (const char* c = price; *c != '\0' && n + 1 < sizeof(now); ++c)
        now[n++] = std::isdigit(static_cast<unsigned char>(*c)) ? '0' : *c;
    now[n] = '\0';
    if (g_price_slot.asset != asset || n > std::strlen(g_price_slot.sample)) {
        g_price_slot.asset = asset;
        std::snprintf(g_price_slot.sample, sizeof(g_price_slot.sample), "%s", now);
    }
    return g_price_slot.sample;
}

}  // namespace

void draw_menu_bar_status(PanelContext& ctx) {
    // The network is spelled out: this is the one place that says whether an order placed
    // from this window spends real money.
    ImGui::TextColored(kColorTextMuted, "Hyperliquid");
    ImGui::SameLine(0.0F, 6.0F);
    ImGui::TextColored(ctx.mainnet ? kColorTextPrimary : kColorWarning, "%s",
                       ctx.mainnet ? "Mainnet" : "Testnet");

    const UiEventStore& events = event_store();
    const bool quotes = ctx.instrument.valid() && (ctx.instrument.bbo.has_execution_bid() ||
                                                   ctx.instrument.bbo.has_execution_ask());
    ImGui::SameLine(0.0F, 28.0F);
    connection("Market", events.market_conn(), quotes,
               "The market data connection and its ping round trip. A quote is about half\n"
               "that old when it arrives. Amber: connected, but no quotes yet.");
    ImGui::SameLine(0.0F, 20.0F);
    connection("Account", events.user_conn(), ctx.portfolio.account_valid,
               "The account connection and its ping round trip. An order costs the whole\n"
               "round trip before its acknowledgement is back. Amber: connected, but the\n"
               "account has not loaded yet.");
    if (const uint64_t dropped = ctx.bridge.dropped_events(); dropped != 0) {
        ImGui::SameLine(0.0F, 20.0F);
        ImGui::TextColored(kColorWarning, "%llu updates dropped",
                           static_cast<unsigned long long>(dropped));
    }
    account_button(ctx);
}

void draw_instruments(PanelContext& ctx) {
    constexpr ImGuiWindowFlags kFlags =
        ImGuiWindowFlags_NoScrollbar | ImGuiWindowFlags_NoScrollWithMouse;
    if (!ImGui::Begin(kWindowInstruments, nullptr, kFlags) || ctx.universe.count == 0) {
        if (ctx.universe.count == 0)
            ImGui::TextDisabled("loading markets...");
        ImGui::End();
        return;
    }
    // Everything is placed by hand on one block two text lines tall: the picker and the
    // price centred on it, the rest as a label over its value.
    const ImGuiStyle& style = ImGui::GetStyle();
    const float line = ImGui::GetTextLineHeight();
    const float block = line * 2.0F + style.ItemSpacing.y;
    const float top = ImGui::GetCursorPosY();
    float x = ImGui::GetCursorPosX();

    ImGui::SetCursorPos(ImVec2(x, top + (block - ImGui::GetFrameHeight()) * 0.5F));
    coin_picker(ctx);
    x += kCoinComboWidth + 20.0F;
    if (!ctx.instrument.valid()) {
        ImGui::SetCursorPos(ImVec2(x, top + (block - line) * 0.5F));
        ImGui::TextDisabled("waiting for market data...");
        ImGui::End();
        return;
    }

    char buf[32];
    const md::AssetCtx& asset = ctx.instrument.ctx;
    format_px(asset.mark_px(), ctx.sz_decimals, buf, sizeof(buf));
    const char* sample = price_sample(ctx.instrument.asset, buf);

    ImGui::PushFont(nullptr, kPriceFontSize);
    const float price_w = text_width(sample);
    ImGui::SetCursorPos(ImVec2(x, top + (block - ImGui::GetTextLineHeight()) * 0.5F));
    slot_text(price_w, kColorTextPrimary, buf);
    ImGui::PopFont();
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip("Mark price: what margin, P&L and liquidations are measured against.");
    x += price_w + kMetricGap;

    // A label over its value. `sample` is the widest value the slot has to hold.
    const auto metric = [&](const char* label, const char* widest, const char* value,
                            const ImVec4& color) {
        const float width = std::max(text_width(label), text_width(widest));
        ImGui::SetCursorPos(ImVec2(x, top));
        ImGui::TextColored(kColorTextMuted, "%s", label);
        ImGui::SetCursorPos(ImVec2(x, top + line + style.ItemSpacing.y));
        slot_text(width, color, value);
        x += width + kMetricGap;
    };
    metric("Oracle", sample, format_px(asset.oracle_px(), ctx.sz_decimals, buf, sizeof(buf)),
           kColorTextPrimary);
    const int64_t change =
        asset.prev_day_px() > 0
            ? static_cast<int64_t>(static_cast<__int128>(asset.mark_px() - asset.prev_day_px()) *
                                   kScale / asset.prev_day_px())
            : 0;
    metric("24h Change", "-000.00%", format_pct(change, 2, buf, sizeof(buf)),
           change < 0 ? kColorAsk : kColorBid);
    metric("24h Volume", "$00,000,000,000.00",
           format_usd(asset.day_notional_volume(), buf, sizeof(buf)), kColorTextPrimary);
    // Open interest arrives in coins; show it as the notional a trader recognises.
    metric("Open Interest", "$00,000,000,000.00",
           format_usd(notional(asset.mark_px(), asset.open_interest()), buf, sizeof(buf)),
           kColorTextPrimary);

    const auto funding_s = static_cast<unsigned>(ms_to_next_funding(ctx.now_ms) / 1000);
    const float rate_w = text_width("-0.0000%");
    ImGui::SetCursorPos(ImVec2(x, top));
    ImGui::TextColored(kColorTextMuted, "Funding / Countdown");
    ImGui::SetCursorPos(ImVec2(x, top + line + style.ItemSpacing.y));
    slot_text(rate_w, asset.funding_rate_1e8() < 0 ? kColorAsk : kColorBid,
              format_pct(asset.funding_rate_1e8(), 4, buf, sizeof(buf)));
    std::snprintf(buf, sizeof(buf), "%02u:%02u:%02u", funding_s / 3600, funding_s / 60 % 60,
                  funding_s % 60);
    ImGui::SameLine(0.0F, 10.0F);
    slot_text(text_width("00:00:00"), funding_s <= 60 ? kColorWarning : kColorTextPrimary, buf);
    ImGui::End();
}

}  // namespace pc::ui
