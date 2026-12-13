#pragma once

namespace pc::ui {

// Sets the Dock icon from the embedded assets/icon.png. Parsec runs as a bare executable, not
// an app bundle, so without this macOS shows its generic "exec" icon. No-op off macOS.
// Call on the main thread after glfwInit.
void set_dock_icon();

}  // namespace pc::ui
