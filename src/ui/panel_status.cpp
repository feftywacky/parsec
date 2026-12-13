// Diagnostics: the two connections, how fresh each feed is, how the engine loop is keeping
// up, and the notices raised along the way. Numbers are right-aligned in fixed columns.
#include <imgui.h>

#include <algorithm>
#include <cstdint>
#include <cstdio>

#include "core/time.hpp"
#include "ui/app_window.hpp"
#include "ui/panels.hpp"
#include "ui/theme.hpp"
#include "ui/widgets/number_fmt.hpp"

namespace pc::ui {
namespace {

// The engine's timings change every frame and would be unreadable raw, so each is shown as
// its peak over the last half second.
struct Peak {
    uint64_t shown{}, pending{};
    void observe(uint64_t sample) noexcept { pending = std::max(pending, sample); }
    void roll() noexcept {
        shown = pending;
        pending = 0;
    }
};
struct {
    Peak age, tick, tick_max, cmd, batch;
    uint64_t window_start_ns{};
} g_engine;

// The next cell, with its text against the right edge. Null leaves the cell empty.
void right(const char* text, const ImVec4& color = kColorTextPrimary) {
    ImGui::TableNextColumn();
    if (text == nullptr)
        return;
    const float slack = ImGui::GetContentRegionAvail().x - text_width(text);
    if (slack > 0.0F)
        ImGui::SetCursorPosX(ImGui::GetCursorPosX() + slack);
    ImGui::TextColored(color, "%s", text);
}

const char* millis(uint64_t ms, char* out, size_t cap) noexcept {
    char count[32];
    std::snprintf(out, cap, "%s ms", format_count(static_cast<int64_t>(ms), count, sizeof(count)));
    return out;
}

void connection_row(const char* name, const pc_conn* conn) {
    char ping[32], reconnects[32];
    ImGui::TableNextRow();
    ImGui::TableNextColumn();
    ImGui::TextUnformatted(name);
    ImGui::TableNextColumn();
    const bool up = conn != nullptr && conn->state == PC_CONN_CONNECTED;
    const ImVec4& tint = conn == nullptr                       ? kColorTextMuted
                         : up                                  ? kColorBid
                         : conn->state == PC_CONN_RECONNECTING ? kColorWarning
                                                               : kColorAsk;
    status_dot(tint);
    ImGui::SameLine(0.0F, 6.0F);
    ImGui::TextColored(tint, "%s",
                       conn == nullptr                       ? "not connected"
                       : up                                  ? "connected"
                       : conn->state == PC_CONN_RECONNECTING ? "reconnecting"
                                                             : "disconnected");
    right(
        up && conn->rtt_us != 0 ? millis((conn->rtt_us + 500) / 1000, ping, sizeof(ping)) : nullptr,
        up && conn->rtt_us > 250'000 ? kColorWarning : kColorTextPrimary);
    right(nullptr);
    right(nullptr);
    if (conn != nullptr)
        std::snprintf(reconnects, sizeof(reconnects), "%u", conn->reconnects);
    right(conn != nullptr ? reconnects : nullptr, kColorTextMuted);
}

// A feed that only speaks when something changes is not broken by being silent, so this
// reports how long it has been quiet against its own usual pace and leaves the verdict on
// the connection to the rows above.
void feed_row(const char* name, const md::FeedClock& clock, uint64_t now_ns) {
    char every[32], last[32];
    ImGui::TableNextRow();
    ImGui::TableNextColumn();
    ImGui::TextUnformatted(name);
    ImGui::TableNextColumn();
    const bool quiet = clock.quiet(now_ns);
    ImGui::TextColored(quiet ? kColorWarning : kColorTextMuted, "%s",
                       !clock.seen() ? "waiting"
                       : quiet       ? "quiet"
                                     : "live");
    right(nullptr);
    right(clock.cadence_ms != 0 ? millis(clock.cadence_ms, every, sizeof(every)) : nullptr,
          kColorTextMuted);
    right(clock.seen() ? millis(clock.age_ms(now_ns), last, sizeof(last)) : nullptr,
          quiet ? kColorWarning : kColorTextMuted);
    right(nullptr);
}

void draw_readings(PanelContext& ctx) {
    const UiEventStore& events = event_store();
    const uint64_t now_ns = monotonic_ns();
    constexpr ImGuiTableFlags kFlags = ImGuiTableFlags_SizingFixedFit |
                                       ImGuiTableFlags_NoHostExtendX |
                                       ImGuiTableFlags_BordersInnerH;
    if (ImGui::BeginTable("readings", 6, kFlags)) {
        constexpr ImGuiTableColumnFlags kFixed = ImGuiTableColumnFlags_WidthFixed;
        ImGui::TableSetupColumn("name", kFixed, text_width("Best bid and offer"));
        ImGui::TableSetupColumn("state", kFixed, text_width("not connected") + 16.0F);
        for (const char* widest : {"Ping", "Update every", "Last update", "Reconnects"})
            ImGui::TableSetupColumn(widest, kFixed, std::max(text_width(widest), 64.0F) + 12.0F);
        ImGui::TableNextRow();
        ImGui::TableNextColumn();
        ImGui::TextColored(ctx.mainnet ? kColorTextPrimary : kColorWarning, "%s",
                           ctx.mainnet ? "Mainnet" : "Testnet");
        ImGui::TableNextColumn();
        for (const char* heading : {"Ping", "Update every", "Last update", "Reconnects"})
            right(heading, kColorTextMuted);

        connection_row("Market data", events.market_conn());
        connection_row("Account", events.user_conn());
        if (ctx.instrument.valid()) {
            feed_row("Order book", ctx.instrument.clocks.book, now_ns);
            feed_row("Best bid and offer", ctx.instrument.clocks.bbo, now_ns);
            feed_row("Mark price", ctx.instrument.clocks.ctx, now_ns);
        }
        ImGui::EndTable();
    }

    app::DiagnosticsSnapshot d{};
    ctx.bridge.load_diagnostics(d);
    g_engine.age.observe(now_ns > d.publish_mono_ns ? (now_ns - d.publish_mono_ns) / 1000 : 0);
    g_engine.tick.observe(d.engine_tick_us);
    g_engine.tick_max.observe(d.engine_tick_max_us);
    g_engine.cmd.observe(d.engine_cmd_us);
    g_engine.batch.observe(d.engine_batch_events);
    if (now_ns - g_engine.window_start_ns >= 500'000'000) {
        for (Peak* peak :
             {&g_engine.age, &g_engine.tick, &g_engine.tick_max, &g_engine.cmd, &g_engine.batch})
            peak->roll();
        g_engine.window_start_ns = now_ns;
    }

    // Microseconds, always: these figures are compared with each other.
    const float slot = text_width("000,000");
    const auto micros = [slot](const char* label, uint64_t us, bool slow) {
        char count[32];
        ImGui::TextDisabled("%s", label);
        ImGui::SameLine(0.0F, 6.0F);
        slot_text(slot, slow ? kColorWarning : kColorTextPrimary,
                  format_count(static_cast<int64_t>(us), count, sizeof(count)), 1.0F);
        ImGui::SameLine(0.0F, 16.0F);
    };
    ImGui::Spacing();
    ImGui::BeginGroup();
    ImGui::TextUnformatted("Engine");
    ImGui::SameLine(0.0F, 16.0F);
    micros("data age", g_engine.age.shown, g_engine.age.shown > 100'000);
    micros("loop", g_engine.tick.shown, false);
    micros("peak", g_engine.tick_max.shown, g_engine.tick_max.shown > 5'000);
    micros("command wait", g_engine.cmd.shown, g_engine.cmd.shown > 5'000);
    micros("batch", g_engine.batch.shown, false);
    ImGui::NewLine();
    ImGui::EndGroup();
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip(
            "This process, not the network: the peak of each figure over the last half\n"
            "second, in microseconds.\n\n"
            "data age:      how old the data on screen is.\n"
            "loop, peak:    the work in one pass of the engine loop, typical and worst.\n"
            "command wait:  how long an order or setting waited before the engine took it.\n"
            "batch:         updates handled in one pass; high means busy, not slow.");

    if (d.rate_budget_remaining >= 0) {
        // The venue rations actions per address; below this it starts refusing them.
        char left[32];
        const int64_t remaining = d.rate_budget_remaining;
        ImGui::TextUnformatted("Action budget");
        ImGui::SameLine(0.0F, 16.0F);
        ImGui::TextColored(remaining < 100     ? kColorAsk
                           : remaining < 1'000 ? kColorWarning
                                               : kColorTextMuted,
                           "%s left at the venue", format_count(remaining, left, sizeof(left)));
    }
    if (const uint64_t dropped = ctx.bridge.dropped_events(); dropped > 0)
        ImGui::TextColored(kColorWarning, "%llu updates were dropped because the UI fell behind",
                           static_cast<unsigned long long>(dropped));
}

}  // namespace

void draw_status(PanelContext& ctx) {
    if (!ImGui::Begin(kWindowStatus)) {
        ImGui::End();
        return;
    }
    // Readings on the left at their natural width, which is fixed because every figure in
    // them has a slot; notices beside them in what is left.
    ImGui::BeginGroup();
    draw_readings(ctx);
    ImGui::EndGroup();
    ImGui::SameLine(0.0F, 32.0F);
    ImGui::BeginChild("notices", ImVec2(0.0F, 0.0F));
    const UiEventStore& events = event_store();
    const size_t count = events.toast_count();
    ImGui::TextDisabled(count == 0 ? "No notices yet." : "Notices, newest first");
    for (size_t i = count; i-- > 0;) {
        const ToastRow& toast = events.toast_at(i);
        ImGui::TextColored(toast.severity >= 2   ? kColorAsk
                           : toast.severity == 1 ? kColorWarning
                                                 : kColorTextMuted,
                           "%s", toast.text);
    }
    ImGui::EndChild();
    ImGui::End();
}

}  // namespace pc::ui
