#pragma once
// The account dialogs, drawn over the running terminal: market data never waits on them.
//
//   Connect  first run. parsec never stores the account's own key: it creates an agent
//            wallet, uses that key once to approve it, and keeps only the agent key,
//            encrypted. The agent can trade the account but cannot withdraw from it.
//   Unlock   asks for the keystore passphrase.
//   Reset    deletes the local keystores so Connect can run again: the way out of a lost
//            passphrase or an agent approval that has expired.
//
// Unlocking and connecting take seconds (a network round trip, and a key derivation that is
// slow on purpose), so both run off the UI thread and the dialog polls them.
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <string>
#include <thread>

namespace pc::app {
class Engine;
}

namespace pc::ui {

class AccountDialogs {
public:
    AccountDialogs() = default;
    ~AccountDialogs();
    AccountDialogs(const AccountDialogs&) = delete;
    AccountDialogs& operator=(const AccountDialogs&) = delete;

    // Draws whichever dialog the account state calls for. True while one is up.
    bool draw(app::Engine& engine);
    // Brings back a dialog that was put off with "Later".
    void reopen() noexcept { connect_dismissed_ = unlock_dismissed_ = expiry_dismissed_ = false; }

private:
    enum class ConnectStage { Form, Working, Failed, Done };

    void draw_unlock(app::Engine& engine, int auth);
    void draw_connect(app::Engine& engine);
    void draw_reset(app::Engine& engine);
    void start_connect();
    void set_message(std::string text);
    void wipe_secrets() noexcept;

    static constexpr size_t kSecretCap = 256;

    // Typed secrets. Each is zeroed the moment it has been handed on.
    char master_key_[kSecretCap]{};
    char passphrase_[kSecretCap]{};
    char confirm_[kSecretCap]{};
    char typed_confirm_[16]{};  // "MAINNET" or "RESET"

    // Unlock: the keystore's cleartext header, read once to name the account.
    bool peeked_{};
    char account_[64]{};
    uint64_t valid_until_ms_{};
    bool unlock_attempted_{};
    bool unlock_dismissed_{};

    // Connect: runs on a worker thread, which is handed its own copies of the secrets.
    std::thread worker_{};
    std::atomic<ConnectStage> connect_stage_{ConnectStage::Form};
    std::mutex message_mutex_{};
    std::string message_{};  // progress while working, the reason once failed
    std::string keystore_path_{};
    bool mainnet_{};
    bool connect_dismissed_{};

    // Reset.
    bool reset_open_{};
    bool reset_for_expiry_{};  // nothing left to lose, so no typed confirmation
    bool expiry_dismissed_{};
    std::string reset_error_{};
};

}  // namespace pc::ui
