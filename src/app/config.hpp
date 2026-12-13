#pragma once
#include <cstdlib>
#include <string>

namespace pc::app {

// Startup settings, both taken from the command line (src/main.cpp).
struct Config {
    bool mainnet{true};
    std::string keystore_path;  // empty: default_keystore_path(mainnet)

    // ~/.parsec/keystore-<network>.json. One file per network, so a testnet session is never
    // offered a mainnet key.
    [[nodiscard]] static std::string default_keystore_path(bool mainnet) {
        const char* home = std::getenv("HOME");
        return std::string(home != nullptr ? home : ".") +
               (mainnet ? "/.parsec/keystore-mainnet.json" : "/.parsec/keystore-testnet.json");
    }
};

}  // namespace pc::app
