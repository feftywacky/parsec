cmake_minimum_required(VERSION 3.24)
# C and C++ only. The UI uses the GLFW + OpenGL3 backend; enabling Objective-C++ here would
# make CMake compile GLFW's own .m files as Objective-C++.
project(parsec LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

option(PARSEC_BUILD_TESTS "Build Parsec tests" ON)

# Some dependencies still declare cmake_minimum_required(VERSION <3.5), which CMake 4 rejects.
set(CMAKE_POLICY_VERSION_MINIMUM 3.5)
include(cmake/Dependencies.cmake)
unset(CMAKE_POLICY_VERSION_MINIMUM)

# The Rust network layer, imported as the target `parsec_rs`.
corrosion_import_crate(
    MANIFEST_PATH ${CMAKE_CURRENT_SOURCE_DIR}/rust/Cargo.toml
    CRATE_TYPES   staticlib
    PROFILE       release
    LOCKED)

# parsec_core: market data, order helpers, portfolio maths and the engine thread.
file(GLOB PARSEC_CORE_SOURCES CONFIGURE_DEPENDS
    ${CMAKE_CURRENT_SOURCE_DIR}/src/md/*.cpp
    ${CMAKE_CURRENT_SOURCE_DIR}/src/exec/*.cpp
    ${CMAKE_CURRENT_SOURCE_DIR}/src/app/*.cpp)

add_library(parsec_core STATIC ${PARSEC_CORE_SOURCES})
target_include_directories(parsec_core PUBLIC
    ${CMAKE_CURRENT_SOURCE_DIR}/include
    ${CMAKE_CURRENT_SOURCE_DIR}/src)
target_compile_options(parsec_core PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(parsec_core PUBLIC parsec_rs)
if(APPLE)
    target_link_libraries(parsec_core PUBLIC
        "-framework Security" "-framework SystemConfiguration" "-framework CoreFoundation" iconv)
else()
    target_link_libraries(parsec_core PUBLIC pthread dl m)
endif()

# parsec_ui: the Dear ImGui frontend.
file(GLOB PARSEC_UI_SOURCES CONFIGURE_DEPENDS
    ${CMAKE_CURRENT_SOURCE_DIR}/src/ui/*.cpp
    ${CMAKE_CURRENT_SOURCE_DIR}/src/ui/widgets/*.cpp)

include(cmake/EmbedIcon.cmake)
add_library(parsec_ui STATIC ${PARSEC_UI_SOURCES} ${CMAKE_CURRENT_BINARY_DIR}/generated/icon_png.cpp)
target_compile_options(parsec_ui PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(parsec_ui PUBLIC parsec_core imgui glfw OpenGL::GL)

add_executable(parsec src/main.cpp)
target_link_libraries(parsec PRIVATE parsec_ui)

if(PARSEC_BUILD_TESTS)
    include(CTest)
    file(GLOB PARSEC_TEST_SOURCES CONFIGURE_DEPENDS
        ${CMAKE_CURRENT_SOURCE_DIR}/tests/cpp/*.cpp)
    # Links the Rust library too: the ABI test checks both sides of the FFI in one binary.
    add_executable(parsec_tests ${PARSEC_TEST_SOURCES})
    target_link_libraries(parsec_tests PRIVATE parsec_core doctest::doctest)
    add_test(NAME parsec_tests COMMAND parsec_tests)
endif()
