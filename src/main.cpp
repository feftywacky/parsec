// parsec: a desktop trading client for Hyperliquid perpetuals.
#include <sys/resource.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>

#include "app/config.hpp"
#include "app/engine.hpp"
#include "ui/app_window.hpp"

namespace {

void print_usage() {
    std::fputs(
        "usage: parsec [--testnet] [--keystore=PATH]\n"
        "\n"
        "Runs against mainnet by default; pass --testnet for testnet. Signing in happens in\n"
        "the app: it prompts to connect an account on first run, and for the keystore\n"
        "passphrase after that. --keystore overrides ~/.parsec/keystore-<network>.json.\n",
        stderr);
}

// A core dump of this process could contain the unlocked agent key. PARSEC_ALLOW_CORE=1
// keeps dumps for debugging.
void suppress_core_dumps() {
    if (const char* allow = std::getenv("PARSEC_ALLOW_CORE"); allow != nullptr && allow[0] == '1')
        return;
    rlimit limit{0, 0};
    ::setrlimit(RLIMIT_CORE, &limit);
}

}  // namespace

int main(int argc, char** argv) {
    suppress_core_dumps();
    pc::app::Config config{};
    for (int i = 1; i < argc; ++i) {
        const char* arg = argv[i];
        if (std::strcmp(arg, "--testnet") == 0) {
            config.mainnet = false;
        } else if (std::strncmp(arg, "--keystore=", 11) == 0 && arg[11] != '\0') {
            config.keystore_path = arg + 11;
        } else {
            const bool help = std::strcmp(arg, "--help") == 0 || std::strcmp(arg, "-h") == 0;
            if (!help)
                std::fprintf(stderr, "parsec: unrecognized argument '%s'\n", arg);
            print_usage();
            return help ? 0 : 2;
        }
    }
    pc::app::Engine engine(config);
    if (!engine.start()) {
        std::fputs("Could not start the Parsec network engine.\n", stderr);
        return 1;
    }
    return pc::ui::AppWindow(engine).run();
}
