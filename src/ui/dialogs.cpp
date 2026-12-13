#include "ui/dialogs.hpp"

#include <imgui.h>
#include <imgui_internal.h>  // the InputText state, see scrub_input_text()

#include <cstring>
#include <memory>

#include "app/engine.hpp"
#include "core/time.hpp"
#include "parsec/parsec.h"
#include "ui/theme.hpp"

namespace pc::ui {
namespace {

constexpr ImGuiWindowFlags kModalFlags = ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoCollapse;
constexpr uint64_t kDayMs = 24ULL * 60 * 60 * 1000;
constexpr const char* kReadOnlyNote =
    "Dismissing leaves parsec read-only: live market data, no trading.";

// A plain memset of a buffer that is about to die can be optimised away; a volatile write
// cannot.
void zero(char* buffer, size_t len) noexcept {
    volatile char* p = buffer;
    for (size_t i = 0; i < len; ++i)
        p[i] = 0;
}

// ImGui keeps its own heap copies of whatever was typed into the active InputText and does
// not clear them, so wiping only our buffers would leave the secret behind. (Its undo ring
// is out of reach from here and can still hold characters that were typed and then deleted.)
void scrub_input_text() noexcept {
    ImGuiContext* ctx = ImGui::GetCurrentContext();
    if (ctx == nullptr)
        return;
    const auto wipe = [](ImVector<char>& text) {
        if (text.Data != nullptr && text.Size > 0)
            zero(text.Data, static_cast<size_t>(text.Size));
    };
    wipe(ctx->InputTextState.TextA);
    wipe(ctx->InputTextState.TextToRevertTo);
    wipe(ctx->InputTextState.CallbackTextBackup);
    ctx->InputTextState.TextLen = 0;
    wipe(ctx->InputTextDeactivatedState.TextA);
}

void network_banner(bool mainnet, const char* suffix) {
    ImGui::TextColored(mainnet ? kColorAsk : kColorWarning, "%s%s", mainnet ? "MAINNET" : "TESTNET",
                       suffix);
}

void wrapped(const ImVec4& color, const char* text) {
    ImGui::PushStyleColor(ImGuiCol_Text, color);
    ImGui::PushTextWrapPos(0.0F);
    ImGui::TextUnformatted(text);
    ImGui::PopTextWrapPos();
    ImGui::PopStyleColor();
}

bool secret_field(const char* id, char* buffer, size_t cap, ImGuiInputTextFlags extra = 0) {
    ImGui::SetNextItemWidth(-1.0F);
    return ImGui::InputText(id, buffer, cap, ImGuiInputTextFlags_Password | extra);
}

}  // namespace

AccountDialogs::~AccountDialogs() {
    if (worker_.joinable())
        worker_.join();
    wipe_secrets();
}

void AccountDialogs::wipe_secrets() noexcept {
    zero(master_key_, sizeof(master_key_));
    zero(passphrase_, sizeof(passphrase_));
    zero(confirm_, sizeof(confirm_));
    typed_confirm_[0] = '\0';
    scrub_input_text();
}

void AccountDialogs::set_message(std::string text) {
    const std::lock_guard<std::mutex> lock(message_mutex_);
    message_ = std::move(text);
}

bool AccountDialogs::draw(app::Engine& engine) {
    const int auth = engine.auth_status();
    mainnet_ = engine.mainnet();

    // An expired approval is known from the keystore's cleartext header, so it goes straight
    // to the reset offer: asking for a passphrase that cannot help would be a dead end.
    if (auth == PC_AUTH_EXPIRED && !reset_open_ && !expiry_dismissed_) {
        reset_open_ = reset_for_expiry_ = true;
        reset_error_.clear();
    }
    if (reset_open_) {
        draw_reset(engine);
    } else if (auth == PC_AUTH_NO_KEYSTORE && !connect_dismissed_) {
        draw_connect(engine);
    } else if ((auth == PC_AUTH_LOCKED || auth == PC_AUTH_UNLOCKING || auth == PC_AUTH_FAILED) &&
               !unlock_dismissed_) {
        draw_unlock(engine, auth);
    } else {
        return false;
    }
    return true;
}

void AccountDialogs::draw_unlock(app::Engine& engine, int auth) {
    if (!peeked_) {
        peeked_ = true;
        if (pc_keystore_peek(engine.keystore_path().c_str(), account_, sizeof(account_),
                             &valid_until_ms_, nullptr) != 0) {
            account_[0] = '\0';
            valid_until_ms_ = 0;
        }
    }
    const bool unlocking = auth == PC_AUTH_UNLOCKING;

    ImGui::OpenPopup("Unlock Keystore");
    ImGui::SetNextWindowSize(ImVec2(460, 0), ImGuiCond_Appearing);
    if (!ImGui::BeginPopupModal("Unlock Keystore", nullptr, kModalFlags))
        return;
    network_banner(mainnet_, " keystore");
    ImGui::TextWrapped(
        "Enter the passphrase for this keystore. It unlocks the agent key that "
        "signs orders; the key stays in this process and is never written "
        "anywhere.");
    if (account_[0] != '\0')
        ImGui::TextDisabled("Account: %s", account_);
    // The venue enforces the approval's deadline, and what it looks like from here is orders
    // being refused mid-session. Say so while there is still time to act.
    const uint64_t now = unix_ms();
    if (valid_until_ms_ > now && valid_until_ms_ - now <= 14 * kDayMs) {
        const auto days = static_cast<unsigned long long>((valid_until_ms_ - now) / kDayMs);
        ImGui::TextColored(kColorWarning,
                           "Agent approval expires in %llu day%s. Start fresh before then to "
                           "avoid refused orders.",
                           days, days == 1 ? "" : "s");
    }
    ImGui::Separator();

    ImGui::BeginDisabled(unlocking);
    const bool entered = secret_field("##passphrase", passphrase_, sizeof(passphrase_),
                                      ImGuiInputTextFlags_EnterReturnsTrue);
    ImGui::EndDisabled();
    if (unlocking) {
        ImGui::TextColored(kColorWarning, "Unlocking... this takes a few seconds by design.");
    } else if (auth == PC_AUTH_FAILED && unlock_attempted_) {
        const std::string reason = engine.last_error();
        wrapped(kColorAsk, reason.empty() ? "Could not unlock the keystore." : reason.c_str());
    }

    const bool can_submit = !unlocking && passphrase_[0] != '\0';
    ImGui::BeginDisabled(!can_submit);
    const bool clicked = ImGui::Button("Unlock", ImVec2(120, 0));
    ImGui::EndDisabled();
    if (can_submit && (clicked || entered)) {
        engine.unlock(passphrase_);  // zeroes the buffer itself; wiped again regardless
        unlock_attempted_ = true;
        wipe_secrets();
    }
    ImGui::BeginDisabled(unlocking);
    ImGui::SameLine();
    if (ImGui::Button("Trade later", ImVec2(120, 0))) {
        wipe_secrets();
        unlock_dismissed_ = true;
        ImGui::CloseCurrentPopup();
    }
    ImGui::SameLine();
    if (ImGui::Button("Start fresh...", ImVec2(120, 0))) {
        wipe_secrets();
        reset_open_ = true;
        reset_for_expiry_ = false;
        reset_error_.clear();
        ImGui::CloseCurrentPopup();
    }
    if (ImGui::IsItemHovered())
        ImGui::SetTooltip(
            "Forgot the passphrase? Delete this keystore and approve a new agent wallet.");
    ImGui::EndDisabled();
    ImGui::TextDisabled("%s", kReadOnlyNote);
    ImGui::EndPopup();
}

void AccountDialogs::start_connect() {
    if (worker_.joinable())
        worker_.join();  // a retry after a failure
    // The worker gets its own copies on the heap, so nothing it wipes is being read by the
    // UI thread and moving the job into the thread copies no secret.
    struct Job {
        char master_key[kSecretCap];
        char passphrase[kSecretCap];
    };
    auto job = std::make_unique<Job>();
    std::memcpy(job->master_key, master_key_, kSecretCap);
    std::memcpy(job->passphrase, passphrase_, kSecretCap);
    zero(master_key_, sizeof(master_key_));
    scrub_input_text();
    set_message("Generating agent wallet...");
    connect_stage_.store(ConnectStage::Working, std::memory_order_release);

    worker_ = std::thread([this, job = std::move(job), mainnet = mainnet_, path = keystore_path_] {
        pc_setup* setup = pc_setup_begin(mainnet);
        const char* failure = nullptr;
        if (setup == nullptr) {
            failure = "Could not start connecting";
        } else if (pc_setup_sign_with_master(setup, job->master_key) != 0) {
            failure = "Could not sign the approval";
        } else {
            set_message("Approving the agent wallet at the venue...");
            if (pc_setup_submit(setup) != 0) {
                failure = "The venue rejected the approval";
            } else {
                set_message("Encrypting the keystore...");
                if (pc_setup_write_keystore(setup, job->passphrase, path.c_str()) != 0)
                    failure = "Approved, but could not write the keystore";
            }
        }
        zero(job->master_key, kSecretCap);
        zero(job->passphrase, kSecretCap);
        if (failure != nullptr) {
            char reason[256]{};
            std::string text = failure;
            if (setup != nullptr && pc_setup_last_error(setup, reason, sizeof(reason)) > 0)
                text.append(": ").append(reason);
            set_message(std::move(text));
        }
        pc_setup_free(setup);
        connect_stage_.store(failure != nullptr ? ConnectStage::Failed : ConnectStage::Done,
                             std::memory_order_release);
    });
}

void AccountDialogs::draw_connect(app::Engine& engine) {
    const ConnectStage stage = connect_stage_.load(std::memory_order_acquire);
    if (stage == ConnectStage::Done) {
        worker_.join();
        // The keystore now exists: point the engine at it and unlock with the passphrase
        // that was just chosen, so it is not asked for twice.
        engine.set_keystore_path(keystore_path_);
        engine.unlock(passphrase_);
        unlock_attempted_ = true;
        wipe_secrets();
        connect_stage_.store(ConnectStage::Form, std::memory_order_release);
        peeked_ = false;
        return;
    }
    if (keystore_path_.empty())
        keystore_path_ = engine.keystore_path();
    const bool working = stage == ConnectStage::Working;

    ImGui::OpenPopup("Connect Account");
    ImGui::SetNextWindowSize(ImVec2(560, 0), ImGuiCond_Appearing);
    if (!ImGui::BeginPopupModal("Connect Account", nullptr, kModalFlags))
        return;
    network_banner(mainnet_, mainnet_ ? " -- real funds" : "");
    ImGui::TextWrapped(
        "parsec does not store your wallet's key. It creates a separate agent "
        "wallet, uses your key once to approve it, and stores only the agent "
        "key, encrypted. The agent can trade this account but cannot withdraw "
        "from it.");
    ImGui::Separator();

    ImGui::BeginDisabled(working);
    ImGui::TextUnformatted("1. Wallet private key");
    ImGui::TextDisabled("   Signs one approval, then wiped. Never stored, never sent.");
    secret_field("##master", master_key_, sizeof(master_key_));
    ImGui::Spacing();
    ImGui::TextUnformatted("2. Choose a keystore passphrase");
    ImGui::TextDisabled("   A new password. It encrypts the agent key on this machine, and");
    ImGui::TextDisabled("   parsec asks for it each time it starts.");
    secret_field("##pass", passphrase_, sizeof(passphrase_));
    ImGui::TextUnformatted("3. Confirm that passphrase");
    secret_field("##confirm", confirm_, sizeof(confirm_));
    bool confirmed = true;
    if (mainnet_) {
        ImGui::TextColored(kColorWarning, "Type MAINNET to confirm:");
        ImGui::SetNextItemWidth(-1.0F);
        ImGui::InputText("##typed", typed_confirm_, sizeof(typed_confirm_));
        confirmed = std::strcmp(typed_confirm_, "MAINNET") == 0;
    }
    ImGui::EndDisabled();

    const bool filled = master_key_[0] != '\0' && passphrase_[0] != '\0';
    const bool match = std::strcmp(passphrase_, confirm_) == 0;
    if (working || stage == ConnectStage::Failed) {
        const std::lock_guard<std::mutex> lock(message_mutex_);
        wrapped(working ? kColorWarning : kColorAsk, message_.c_str());
    } else if (passphrase_[0] != '\0' && !match) {
        ImGui::TextColored(kColorAsk, "Passphrases do not match.");
    } else {
        ImGui::TextDisabled("Keystore: %s", keystore_path_.c_str());
    }

    ImGui::BeginDisabled(working || !filled || !match || !confirmed);
    if (ImGui::Button("Connect account", ImVec2(160, 0)))
        start_connect();
    ImGui::EndDisabled();
    ImGui::SameLine();
    ImGui::BeginDisabled(working);
    if (ImGui::Button("Later", ImVec2(120, 0))) {
        wipe_secrets();
        connect_dismissed_ = true;
        ImGui::CloseCurrentPopup();
    }
    ImGui::EndDisabled();
    ImGui::EndPopup();
}

void AccountDialogs::draw_reset(app::Engine& engine) {
    const char* title = reset_for_expiry_ ? "Agent Approval Expired" : "Reset All Accounts";
    ImGui::OpenPopup(title);
    ImGui::SetNextWindowSize(ImVec2(560, 0), ImGuiCond_Appearing);
    if (!ImGui::BeginPopupModal(title, nullptr, kModalFlags))
        return;
    network_banner(mainnet_, mainnet_ ? " -- real funds" : "");
    if (reset_for_expiry_) {
        ImGui::TextWrapped(
            "This keystore's agent wallet has passed its approval deadline. The "
            "venue no longer accepts orders signed by it, and no passphrase "
            "changes that.");
        ImGui::Spacing();
        ImGui::TextWrapped(
            "To trade again, approve a fresh agent wallet. That needs your "
            "wallet's key once more, for one signature, and a passphrase for "
            "the new keystore.");
    } else {
        ImGui::TextWrapped(
            "This deletes every keystore on this machine -- both mainnet and "
            "testnet -- and returns parsec to its first-run state.");
        ImGui::Spacing();
        wrapped(kColorAsk,
                "The agent keys in them are the only copies. They cannot be "
                "recovered from a passphrase, a seed phrase, or your wallet.");
    }
    ImGui::Spacing();
    ImGui::TextDisabled(
        "Your funds are untouched. An agent key can trade but never withdraw, and it is\n"
        "separate from your wallet's key, which parsec has never stored.");
    ImGui::TextDisabled(
        "This clears parsec's local copy only. The approval itself stays on file at the\n"
        "venue until it lapses; revoking it needs the wallet key parsec does not keep.");
    ImGui::Separator();

    // A working keystore is only destroyed on an unambiguous signal; an expired one is
    // already useless, so the button is enough.
    bool confirmed = true;
    if (!reset_for_expiry_) {
        ImGui::TextColored(kColorWarning, "Type RESET to confirm:");
        ImGui::SetNextItemWidth(-1.0F);
        ImGui::InputText("##typed", typed_confirm_, sizeof(typed_confirm_));
        confirmed = std::strcmp(typed_confirm_, "RESET") == 0;
    }
    if (!reset_error_.empty())
        wrapped(kColorAsk, reset_error_.c_str());

    ImGui::BeginDisabled(!confirmed);
    if (ImGui::Button(reset_for_expiry_ ? "Approve a new agent" : "Delete keystores",
                      ImVec2(180, 0))) {
        if (engine.reset_accounts() < 0) {
            reset_error_ = engine.last_error();
            if (reset_error_.empty())
                reset_error_ = "Could not delete the keystores.";
        } else {
            // The engine now reports no keystore, so the connect dialog takes over. Forget
            // everything remembered about the account that was just removed.
            wipe_secrets();
            reset_open_ = false;
            peeked_ = false;
            unlock_attempted_ = unlock_dismissed_ = connect_dismissed_ = false;
            keystore_path_.clear();
            ImGui::CloseCurrentPopup();
        }
    }
    ImGui::EndDisabled();
    ImGui::SameLine();
    if (ImGui::Button(reset_for_expiry_ ? "Later" : "Cancel", ImVec2(120, 0))) {
        // "Later" has to stick, or the expired state would reopen this on the next frame.
        expiry_dismissed_ = expiry_dismissed_ || reset_for_expiry_;
        typed_confirm_[0] = '\0';
        reset_open_ = false;
        ImGui::CloseCurrentPopup();
    }
    ImGui::TextDisabled("%s", kReadOnlyNote);
    ImGui::EndPopup();
}

}  // namespace pc::ui
