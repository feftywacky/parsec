#include "ui/app_window.hpp"

#include <GLFW/glfw3.h>
#include <imgui.h>
#include <imgui_impl_glfw.h>
#include <imgui_impl_opengl3.h>
#include <imgui_internal.h>  // DockBuilder*, for the default layout

#include <algorithm>
#include <cstdio>
#include <initializer_list>
#include <memory>

#include "core/time.hpp"
#include "ui/dialogs.hpp"
#include "ui/dock_icon.hpp"
#include "ui/theme.hpp"
#include "ui/ui_event_store.hpp"

namespace pc::ui {
namespace {

// Redraw at 60 fps while something is happening and at 10 fps otherwise, so an idle terminal
// costs almost nothing. Input wakes the loop at once whatever the timeout.
constexpr double kIdleFps = 10.0;
constexpr double kActiveFps = 60.0;
constexpr int kActiveFrameHold = 30;  // frames to stay active after the last activity

void build_default_layout(ImGuiID dockspace) {
    ImGui::DockBuilderRemoveNode(dockspace);
    ImGui::DockBuilderAddNode(dockspace, ImGuiDockNodeFlags_DockSpace);
    ImGui::DockBuilderSetNodeSize(dockspace, ImGui::GetMainViewport()->Size);

    // The instrument strip across the top, account tabs along the bottom, and between them
    // the chart with the book and the ticket to its right.
    // The side panels are sized in pixels within limits, so they stay usable on a laptop
    // screen and do not sprawl on a wide one; the chart takes what is left.
    const ImVec2 area = ImGui::GetMainViewport()->Size;
    const float strip = instrument_strip_height();
    const float below = std::max(area.y - strip, 1.0F);
    const float ticket_w = std::clamp(area.x * 0.20F, 320.0F, 420.0F);
    const float book_w = std::clamp(area.x * 0.21F, 320.0F, 440.0F);
    const float bottom_h = std::clamp(area.y * 0.24F, 200.0F, 320.0F);
    ImGuiID top{}, bottom{}, ticket{}, book{}, chart{}, rest{};
    ImGui::DockBuilderSplitNode(dockspace, ImGuiDir_Up, strip / area.y, &top, &rest);
    ImGui::DockBuilderSplitNode(rest, ImGuiDir_Down, bottom_h / below, &bottom, &rest);
    ImGui::DockBuilderSplitNode(rest, ImGuiDir_Right, ticket_w / area.x, &ticket, &rest);
    ImGui::DockBuilderSplitNode(rest, ImGuiDir_Right, book_w / std::max(area.x - ticket_w, 1.0F),
                                &book, &chart);
    // The strip is a header, not a panel: no tab, a fixed height, nothing docks into it.
    ImGui::DockBuilderSetNodeSize(top, ImVec2(area.x, strip));
    if (ImGuiDockNode* node = ImGui::DockBuilderGetNode(top))
        node->SetLocalFlags(node->LocalFlags | ImGuiDockNodeFlags_NoTabBar |
                            ImGuiDockNodeFlags_NoResizeY | ImGuiDockNodeFlags_NoDockingOverMe |
                            ImGuiDockNodeFlags_NoDockingSplit);

    ImGui::DockBuilderDockWindow(kWindowInstruments, top);
    ImGui::DockBuilderDockWindow(kWindowChart, chart);
    ImGui::DockBuilderDockWindow(kWindowTicket, ticket);
    for (const char* name : {kWindowOrderBook, kWindowTrades})
        ImGui::DockBuilderDockWindow(name, book);
    for (const char* name : {kWindowPositions, kWindowOpenOrders, kWindowBalances, kWindowFills,
                             kWindowFunding, kWindowOrderHistory, kWindowStatus})
        ImGui::DockBuilderDockWindow(name, bottom);
    ImGui::DockBuilderFinish(dockspace);
}

}  // namespace

// Draws every panel from this frame's snapshots. True if the touch moved since the last
// frame: a moving market is worth 60 fps, a still book is not.
bool AppWindow::draw_frame() {
    static app::InstrumentSnapshot instrument;
    static app::AssetUniverseSnapshot universe;
    static app::PortfolioSnapshot portfolio;
    app::UiBridge& bridge = engine_.bridge();
    bridge.load_instrument(instrument);
    bridge.load_universe(universe);
    bridge.load_portfolio(portfolio);
    event_store().drain(bridge);
    const pc_bbo& bbo = instrument.bbo.value;
    const bool touch_moved = bbo.bid.px != last_bbo_.bid.px || bbo.bid.sz != last_bbo_.bid.sz ||
                             bbo.ask.px != last_bbo_.ask.px || bbo.ask.sz != last_bbo_.ask.sz;
    last_bbo_ = bbo;

    const uint32_t active = engine_.active_asset();
    view_.active_asset = active;
    uint8_t sz_decimals = 0;
    for (uint32_t i = 0; i < universe.count; ++i) {
        if (universe.assets[i].asset == active)
            sz_decimals = universe.assets[i].sz_decimals;
    }
    PanelContext ctx{
        instrument, universe,  portfolio,   engine_.ui_market(active), bridge,
        view_,      unix_ms(), sz_decimals, engine_.mainnet(),         engine_.auth_status()};

    // A host window that fills the viewport and holds the menu bar and the dock space.
    const ImGuiViewport* viewport = ImGui::GetMainViewport();
    ImGui::SetNextWindowPos(viewport->WorkPos);
    ImGui::SetNextWindowSize(viewport->WorkSize);
    ImGui::SetNextWindowViewport(viewport->ID);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, 0.0F);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0F);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0.0F, 0.0F));
    ImGui::Begin("##host", nullptr,
                 ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoMove |
                     ImGuiWindowFlags_NoBringToFrontOnFocus | ImGuiWindowFlags_NoNavFocus |
                     ImGuiWindowFlags_NoDocking | ImGuiWindowFlags_MenuBar);
    ImGui::PopStyleVar(3);
    if (ImGui::BeginMenuBar()) {
        draw_menu_bar_status(ctx);
        ImGui::EndMenuBar();
    }
    const ImGuiID dockspace = ImGui::GetID("dockspace");
    if (!layout_built_) {
        build_default_layout(dockspace);
        layout_built_ = true;
    }
    ImGui::DockSpace(dockspace);
    ImGui::End();

    // The book is drawn before the ticket so a clicked level reaches it in the same frame.
    draw_instruments(ctx);
    draw_chart(ctx);
    draw_book(ctx);
    draw_trades(ctx);
    draw_ticket(ctx);
    draw_positions(ctx);
    draw_open_orders(ctx);
    draw_balances(ctx);
    draw_fills(ctx);
    draw_funding(ctx);
    draw_order_history(ctx);
    draw_status(ctx);
    if (ImGui::GetFrameCount() == 1)
        ImGui::SetWindowFocus(kWindowPositions);  // the tab in front of its dock at startup
    draw_tab_underlines();
    return touch_moved;
}

int AppWindow::run() {
    glfwSetErrorCallback([](int error, const char* description) {
        std::fprintf(stderr, "GLFW error %d: %s\n", error, description);
    });
    if (!glfwInit()) {
        std::fputs("GLFW initialization failed.\n", stderr);
        return 1;
    }
#if defined(__APPLE__)
    const char* glsl_version = "#version 150";
    glfwWindowHint(GLFW_CONTEXT_VERSION_MAJOR, 3);
    glfwWindowHint(GLFW_CONTEXT_VERSION_MINOR, 2);
    glfwWindowHint(GLFW_OPENGL_PROFILE, GLFW_OPENGL_CORE_PROFILE);
    glfwWindowHint(GLFW_OPENGL_FORWARD_COMPAT, GLFW_TRUE);
#else
    const char* glsl_version = "#version 130";
    glfwWindowHint(GLFW_CONTEXT_VERSION_MAJOR, 3);
    glfwWindowHint(GLFW_CONTEXT_VERSION_MINOR, 0);
#endif

    // Fill the screen's work area as an ordinary window: real fullscreen would take over the
    // display, which is wrong for something that is tabbed away from all day.
    int x = 0, y = 0, width = 1280, height = 800;
    bool placed = false;
    if (GLFWmonitor* monitor = glfwGetPrimaryMonitor()) {
        int area_w = 0, area_h = 0;
        glfwGetMonitorWorkarea(monitor, &x, &y, &area_w, &area_h);
        if (area_w > 0 && area_h > 0) {
            width = area_w;
            height = area_h;
            placed = true;
        }
    }
    window_ = glfwCreateWindow(width, height, "Parsec", nullptr, nullptr);
    if (window_ == nullptr) {
        glfwTerminate();
        return 1;
    }
    if (placed)
        glfwSetWindowPos(window_, x, y);
    set_dock_icon();
    glfwMakeContextCurrent(window_);
    glfwSwapInterval(1);

    IMGUI_CHECKVERSION();
    ImGui::CreateContext();
    ImGuiIO& io = ImGui::GetIO();
    io.ConfigFlags |= ImGuiConfigFlags_DockingEnable;
    io.IniFilename = nullptr;  // the same default layout every run
    load_ui_font();
    apply_theme();
    ImGui_ImplGlfw_InitForOpenGL(window_, true);
    ImGui_ImplOpenGL3_Init(glsl_version);

    auto dialogs = std::make_unique<AccountDialogs>();
    int active_hold = kActiveFrameHold;
    while (!glfwWindowShouldClose(window_)) {
        glfwWaitEventsTimeout(1.0 / (active_hold > 0 ? kActiveFps : kIdleFps));
        ImGui_ImplOpenGL3_NewFrame();
        ImGui_ImplGlfw_NewFrame();
        ImGui::NewFrame();
        const bool data_changed = draw_frame();
        if (view_.account_dialog_requested) {
            view_.account_dialog_requested = false;
            dialogs->reopen();
        }
        const bool dialog_up = dialogs->draw(engine_);
        const bool ui_active =
            io.WantTextInput ||
            (io.WantCaptureMouse &&
             (ImGui::IsAnyItemActive() || io.MouseDelta.x != 0.0F || io.MouseDelta.y != 0.0F));
        if (data_changed || ui_active || dialog_up)
            active_hold = kActiveFrameHold;
        else if (active_hold > 0)
            --active_hold;

        ImGui::Render();
        int fb_width = 0, fb_height = 0;
        glfwGetFramebufferSize(window_, &fb_width, &fb_height);
        glViewport(0, 0, fb_width, fb_height);
        glClearColor(kColorBg.x, kColorBg.y, kColorBg.z, 1.0F);
        glClear(GL_COLOR_BUFFER_BIT);
        ImGui_ImplOpenGL3_RenderDrawData(ImGui::GetDrawData());
        glfwSwapBuffers(window_);
    }

    dialogs.reset();  // wipes what was typed while ImGui's own copies still exist
    ImGui_ImplOpenGL3_Shutdown();
    ImGui_ImplGlfw_Shutdown();
    ImGui::DestroyContext();
    glfwDestroyWindow(window_);
    glfwTerminate();
    return 0;
}

}  // namespace pc::ui
