# Embeds assets/icon.png as a byte array, so the bare executable can set its own Dock icon.
set(PARSEC_ICON_PNG ${CMAKE_CURRENT_SOURCE_DIR}/assets/icon.png)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS ${PARSEC_ICON_PNG})
file(READ ${PARSEC_ICON_PNG} _icon_hex HEX)
string(REGEX REPLACE "([0-9a-f][0-9a-f])" "0x\\1," _icon_bytes "${_icon_hex}")
file(SIZE ${PARSEC_ICON_PNG} _icon_size)
file(CONFIGURE OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/generated/icon_png.cpp CONTENT
"// Generated from assets/icon.png by cmake/EmbedIcon.cmake.
#include <cstddef>
namespace pc::ui {
extern const unsigned char kIconPng[] = {${_icon_bytes}};
extern const std::size_t kIconPngSize = ${_icon_size};
}  // namespace pc::ui
")
unset(_icon_hex)
unset(_icon_bytes)
