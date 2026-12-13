#pragma once
#include <imgui.h>

namespace pc::ui {

// Call once after ImGui::CreateContext() and before the first frame.
void apply_theme();
void load_ui_font();
// Marks the selected tab of every visible tab bar with a rule under its label. Call once per
// frame after all panels have been submitted.
void draw_tab_underlines();

// --- layout that holds still ---------------------------------------------------------------
// A value that changes while it is on screen is drawn in a slot sized for the widest text it
// is expected to show, so nothing beside it moves when it changes.

// The width of `sample`, for sizing a slot: text_width("-$000,000.00").
float text_width(const char* sample);
// Draws `text` in a slot `width` wide and advances by exactly that much. A text wider than
// its slot widens it instead of being cut off. `align`: 0 left, 1 right.
void slot_text(float width, const ImVec4& color, const char* text, float align = 0.0F);
// "Label value" with the value in a slot: one cell of a summary strip.
void stat(const char* label, float value_width, const ImVec4& color, const char* value);
// A small filled circle on the text line, for a connection's state.
void status_dot(const ImVec4& color);

// A quiet palette: one neutral dark grey for every surface, and soft colours that carry
// meaning rather than decoration. Separation comes from borders and hover overlays.
inline constexpr ImVec4 kColorBg{0.122F, 0.125F, 0.137F, 1.0F};        // #1F2023
inline constexpr ImVec4 kColorBgRaised{0.157F, 0.165F, 0.180F, 1.0F};  // #282A2E inputs, chips
// Popups and dialogs sit below the ground, so the inputs and buttons in them still stand out.
inline constexpr ImVec4 kColorBgSunken{0.098F, 0.102F, 0.114F, 1.0F};     // #191A1D
inline constexpr ImVec4 kColorBorder{0.204F, 0.216F, 0.235F, 1.0F};       // #34373C
inline constexpr ImVec4 kColorTextPrimary{0.827F, 0.839F, 0.855F, 1.0F};  // #D3D6DA
inline constexpr ImVec4 kColorTextMuted{0.525F, 0.549F, 0.584F, 1.0F};    // #868C95

inline constexpr ImVec4 kColorBid{0.361F, 0.761F, 0.600F, 1.0F};      // long / buy   #5CC299
inline constexpr ImVec4 kColorAsk{0.863F, 0.439F, 0.490F, 1.0F};      // short / sell #DC707D
inline constexpr ImVec4 kColorWarning{0.824F, 0.682F, 0.427F, 1.0F};  // #D2AE6D
inline constexpr ImVec4 kColorAccent{0.541F, 0.643F, 0.784F, 1.0F};   // selection    #8AA4C8
// Filled areas that stand in for a quantity (depth bars): opaque tints of the ground, so they
// read the same whatever they are painted over.
inline constexpr ImVec4 kColorBidMuted{0.173F, 0.267F, 0.239F, 1.0F};  // #2C443D
inline constexpr ImVec4 kColorAskMuted{0.286F, 0.196F, 0.216F, 1.0F};  // #493237

}  // namespace pc::ui
