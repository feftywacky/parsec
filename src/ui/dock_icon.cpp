#include "ui/dock_icon.hpp"

#if defined(__APPLE__)
#include <objc/message.h>
#include <objc/runtime.h>

#include <cstddef>

extern "C" void* objc_autoreleasePoolPush(void);
extern "C" void objc_autoreleasePoolPop(void* pool);

namespace pc::ui {

extern const unsigned char kIconPng[];
extern const std::size_t kIconPngSize;

// Plain C++ through the Objective-C runtime: the build has Objective-C++ disabled (see
// CMakeLists.txt), and GLFW already links AppKit.
void set_dock_icon() {
    void* pool = objc_autoreleasePoolPush();
    auto send_cls = [](const char* cls, const char* sel) {
        return reinterpret_cast<id (*)(Class, SEL)>(objc_msgSend)(objc_getClass(cls),
                                                                  sel_registerName(sel));
    };
    id data = reinterpret_cast<id (*)(Class, SEL, const void*, unsigned long)>(objc_msgSend)(
        objc_getClass("NSData"), sel_registerName("dataWithBytes:length:"), kIconPng,
        static_cast<unsigned long>(kIconPngSize));
    id image = send_cls("NSImage", "alloc");
    image = reinterpret_cast<id (*)(id, SEL, id)>(objc_msgSend)(
        image, sel_registerName("initWithData:"), data);
    if (image != nullptr) {
        id app = send_cls("NSApplication", "sharedApplication");
        reinterpret_cast<void (*)(id, SEL, id)>(objc_msgSend)(
            app, sel_registerName("setApplicationIconImage:"), image);
        reinterpret_cast<void (*)(id, SEL)>(objc_msgSend)(image, sel_registerName("release"));
    }
    objc_autoreleasePoolPop(pool);
}

}  // namespace pc::ui
#else
namespace pc::ui {
void set_dock_icon() {}
}  // namespace pc::ui
#endif
