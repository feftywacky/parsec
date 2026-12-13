#pragma once
#include "app/engine.hpp"
#include "ui/panels.hpp"

struct GLFWwindow;

namespace pc::ui {

// Panel window names: each panel calls ImGui::Begin with its own, and the default layout
// docks them by these names.
inline constexpr const char* kWindowInstruments = "Instruments";
inline constexpr const char* kWindowChart = "Chart";
inline constexpr const char* kWindowOrderBook = "Order Book";
inline constexpr const char* kWindowTrades = "Trades";
inline constexpr const char* kWindowTicket = "Ticket";
inline constexpr const char* kWindowPositions = "Positions";
inline constexpr const char* kWindowOpenOrders = "Open Orders";
inline constexpr const char* kWindowBalances = "Balances";
inline constexpr const char* kWindowFills = "Trade History";
inline constexpr const char* kWindowFunding = "Funding History";
inline constexpr const char* kWindowOrderHistory = "Order History";
inline constexpr const char* kWindowStatus = "Status";

class AppWindow {
public:
    explicit AppWindow(app::Engine& engine) : engine_(engine) {}

    // Opens the window and runs the UI until it is closed. Returns the process exit code.
    int run();

private:
    bool draw_frame();

    app::Engine& engine_;
    GLFWwindow* window_{};
    bool layout_built_{};
    ViewState view_{};
    pc_bbo last_bbo_{};
};

}  // namespace pc::ui
