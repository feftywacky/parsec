#include "ui/theme.hpp"

#include <imgui_internal.h>  // tab bars and dock nodes, for draw_tab_underlines()

#include <algorithm>
#include <cstdlib>
#include <initializer_list>

namespace pc::ui {
namespace {

constexpr float kFontSize = 14.0F;

// A text face, optionally with its digits taken from a second face. Columns of prices only
// line up if every digit has the same width, which many proportional faces do not give.
struct FontChoice {
    const char* text;
    unsigned text_face;  // index within a .ttc collection
    const char* digits;  // null: the text face's own digits are already uniform
};

// In order of preference; the first one present on this machine is used.
constexpr FontChoice kFonts[] = {
    // macOS. Avenir Next Medium: one face throughout, with plain digits of uniform width.
    {"/System/Library/Fonts/Avenir Next.ttc", 5, nullptr},
    {"/System/Library/Fonts/SFNS.ttf", 0,
     "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts/SF-Mono-Regular.otf"},
    // Linux.
    {"/usr/share/fonts/truetype/inter/Inter-Regular.ttf", 0,
     "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"},
    {"/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Regular.ttf", 0, nullptr},
    {"/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0, nullptr},
    {"/usr/share/fonts/TTF/DejaVuSans.ttf", 0, nullptr},
};

bool try_font(const FontChoice& choice) {
    static constexpr ImWchar kDigits[] = {'0', '9', 0};
    ImFontAtlas* atlas = ImGui::GetIO().Fonts;
    ImFontConfig config;
    config.FontNo = choice.text_face;
    if (choice.digits != nullptr)
        config.GlyphExcludeRanges = kDigits;
    if (atlas->AddFontFromFileTTF(choice.text, kFontSize, &config) == nullptr)
        return false;
    if (choice.digits != nullptr) {
        ImFontConfig merge;
        merge.MergeMode = true;
        atlas->AddFontFromFileTTF(choice.digits, kFontSize, &merge);
    }
    return true;
}

}  // namespace

// Glyphs are rasterised at the display's pixel density by ImGui itself, so the size here is
// in logical pixels. PARSEC_FONT=/path/to/font.ttf overrides the choice.
void load_ui_font() {
    if (const char* path = std::getenv("PARSEC_FONT"); path != nullptr && path[0] != '\0') {
        if (try_font({path, 0, nullptr}))
            return;
    }
    for (const FontChoice& choice : kFonts) {
        if (try_font(choice))
            return;
    }
    // Nothing found: ImGui falls back to its built-in bitmap font.
}

void apply_theme() {
    ImGui::StyleColorsDark();
    ImGuiStyle& style = ImGui::GetStyle();
    style.WindowRounding = 4.0F;
    style.FrameRounding = 3.0F;
    style.PopupRounding = 4.0F;
    style.ScrollbarRounding = 3.0F;
    style.GrabRounding = 3.0F;
    style.TabRounding = 3.0F;
    style.WindowBorderSize = 1.0F;
    style.FrameBorderSize = 1.0F;
    style.WindowPadding = ImVec2(8.0F, 8.0F);
    style.FramePadding = ImVec2(6.0F, 4.0F);
    style.ItemSpacing = ImVec2(6.0F, 4.0F);
    style.WindowMenuButtonPosition = ImGuiDir_None;  // no docking menu arrow beside the tabs

    // Hover and press are translucent overlays on the ground, not further surface colours.
    constexpr ImVec4 kNone{0.0F, 0.0F, 0.0F, 0.0F};
    constexpr ImVec4 kHover{1.0F, 1.0F, 1.0F, 0.06F};
    constexpr ImVec4 kHoverStrong{1.0F, 1.0F, 1.0F, 0.11F};
    constexpr ImVec4 kActive{kColorAccent.x, kColorAccent.y, kColorAccent.z, 0.30F};

    ImVec4* colors = style.Colors;
    for (const ImGuiCol surface :
         {ImGuiCol_WindowBg, ImGuiCol_ChildBg, ImGuiCol_TitleBg, ImGuiCol_TitleBgActive,
          ImGuiCol_TitleBgCollapsed, ImGuiCol_MenuBarBg, ImGuiCol_ScrollbarBg, ImGuiCol_Tab,
          ImGuiCol_TabSelected, ImGuiCol_TabDimmed, ImGuiCol_TabDimmedSelected,
          ImGuiCol_DockingEmptyBg, ImGuiCol_TableHeaderBg})
        colors[surface] = kColorBg;
    for (const ImGuiCol line : {ImGuiCol_Border, ImGuiCol_Separator, ImGuiCol_SeparatorHovered,
                                ImGuiCol_TableBorderStrong, ImGuiCol_TableBorderLight})
        colors[line] = kColorBorder;
    for (const ImGuiCol mark :
         {ImGuiCol_CheckMark, ImGuiCol_SliderGrab, ImGuiCol_SliderGrabActive,
          ImGuiCol_SeparatorActive, ImGuiCol_PlotLines, ImGuiCol_PlotHistogram, ImGuiCol_NavCursor})
        colors[mark] = kColorAccent;
    for (const ImGuiCol hover :
         {ImGuiCol_FrameBgHovered, ImGuiCol_FrameBgActive, ImGuiCol_ButtonHovered, ImGuiCol_Header,
          ImGuiCol_TabHovered, ImGuiCol_ResizeGripHovered})
        colors[hover] = kHover;
    for (const ImGuiCol press :
         {ImGuiCol_ButtonActive, ImGuiCol_HeaderActive, ImGuiCol_ResizeGripActive,
          ImGuiCol_DockingPreview, ImGuiCol_TextSelectedBg})
        colors[press] = kActive;
    // The selected tab is marked by draw_tab_underlines(), not by ImGui's overline; rows are
    // not striped.
    for (const ImGuiCol hidden : {ImGuiCol_TabSelectedOverline, ImGuiCol_TabDimmedSelectedOverline,
                                  ImGuiCol_TableRowBg, ImGuiCol_TableRowBgAlt})
        colors[hidden] = kNone;
    colors[ImGuiCol_Text] = kColorTextPrimary;
    colors[ImGuiCol_TextDisabled] = kColorTextMuted;
    colors[ImGuiCol_PopupBg] = kColorBgSunken;
    colors[ImGuiCol_FrameBg] = kColorBgRaised;
    colors[ImGuiCol_Button] = kColorBgRaised;
    colors[ImGuiCol_HeaderHovered] = kHoverStrong;
    colors[ImGuiCol_ScrollbarGrab] = kHoverStrong;
    colors[ImGuiCol_ScrollbarGrabHovered] = ImVec4(1.0F, 1.0F, 1.0F, 0.16F);
    colors[ImGuiCol_ScrollbarGrabActive] = ImVec4(1.0F, 1.0F, 1.0F, 0.22F);
    colors[ImGuiCol_ResizeGrip] = kHover;
    colors[ImGuiCol_ModalWindowDimBg] = ImVec4(0.0F, 0.0F, 0.0F, 0.45F);
}

float text_width(const char* sample) {
    return ImGui::CalcTextSize(sample).x;
}

// Laid out the way ImGui lays out its own text, so a slot sits on the same baseline as the
// labels and buttons beside it.
void slot_text(float width, const ImVec4& color, const char* text, float align) {
    ImGuiWindow* window = ImGui::GetCurrentWindow();
    if (window->SkipItems)
        return;
    const ImVec2 text_size = ImGui::CalcTextSize(text);
    const ImVec2 size(std::max(width, text_size.x), text_size.y);
    const ImVec2 pos(window->DC.CursorPos.x,
                     window->DC.CursorPos.y + window->DC.CurrLineTextBaseOffset);
    ImGui::ItemSize(size, 0.0F);
    if (!ImGui::ItemAdd(ImRect(pos, ImVec2(pos.x + size.x, pos.y + size.y)), 0))
        return;
    window->DrawList->AddText(ImVec2(pos.x + (size.x - text_size.x) * align, pos.y),
                              ImGui::GetColorU32(color), text);
}

void stat(const char* label, float value_width, const ImVec4& color, const char* value) {
    ImGui::TextDisabled("%s", label);
    ImGui::SameLine(0.0F, 6.0F);
    slot_text(value_width, color, value);
}

void status_dot(const ImVec4& color) {
    constexpr float kRadius = 3.5F;
    ImGuiWindow* window = ImGui::GetCurrentWindow();
    if (window->SkipItems)
        return;
    const ImVec2 size(kRadius * 2.0F + 1.0F, ImGui::GetTextLineHeight());
    const ImVec2 pos(window->DC.CursorPos.x,
                     window->DC.CursorPos.y + window->DC.CurrLineTextBaseOffset);
    ImGui::ItemSize(size, 0.0F);
    if (!ImGui::ItemAdd(ImRect(pos, ImVec2(pos.x + size.x, pos.y + size.y)), 0))
        return;
    window->DrawList->AddCircleFilled(ImVec2(pos.x + size.x * 0.5F, pos.y + size.y * 0.5F + 0.5F),
                                      kRadius, ImGui::GetColorU32(color), 16);
}

// ImGui has no underline style for tabs, so the rule is drawn here once every tab bar's
// layout for the frame is final.
void draw_tab_underlines() {
    ImGuiContext& g = *ImGui::GetCurrentContext();
    const ImU32 color = ImGui::GetColorU32(kColorAccent);
    const auto underline = [&](ImGuiTabBar* bar) {
        if (bar == nullptr || bar->CurrFrameVisible != g.FrameCount || bar->Window == nullptr)
            return;
        const ImGuiTabItem* tab = ImGui::TabBarFindTabByID(bar, bar->SelectedTabId);
        if (tab == nullptr || tab->Width <= 0.0F)
            return;
        const float x0 = bar->BarRect.Min.x + tab->Offset - bar->ScrollingAnim;
        const float y = bar->BarRect.Max.y - 1.0F;
        ImDrawList* dl = bar->Window->DrawList;
        dl->PushClipRect(bar->BarRect.Min, ImVec2(bar->BarRect.Max.x, bar->BarRect.Max.y + 2.0F),
                         true);
        dl->AddLine(ImVec2(x0, y), ImVec2(x0 + tab->Width, y), color, 1.0F);
        dl->PopClipRect();
    };
    // Tab bars made with BeginTabBar live in the context's pool; a docked panel's tabs belong
    // to its dock node instead.
    for (int n = 0; n < g.TabBars.GetMapSize(); n++)
        underline(g.TabBars.TryGetMapData(n));
    for (int n = 0; n < g.DockContext.Nodes.Data.Size; n++) {
        if (auto* node = static_cast<ImGuiDockNode*>(g.DockContext.Nodes.Data[n].val_p))
            underline(node->TabBar);
    }
}

}  // namespace pc::ui
