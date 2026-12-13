//! Onboarding: create an agent wallet, have the account's own key approve it once, and
//! store the agent key encrypted.
//!
//! A `pc_setup` handle walks begin -> sign_with_master -> submit -> write_keystore. The
//! master key signs exactly one `approveAgent` and is wiped; the keystore holds only the
//! agent key, which can trade the account but cannot withdraw from it. Every step blocks
//! (a network round trip, then seconds of Argon2id), so the UI drives a handle from a
//! worker thread.
use super::{actions::now_ms, c_str, guard, wipe, write_c_string};
use crate::codec::exchange::ApproveAgentAction;
use crate::codec::string;
use crate::session::{SignatureWire, SignedActionBody};
use crate::signer::agent::{self, approve_agent_digest};
use crate::signer::keystore::Keystore;
use crate::signer::{format_address, recover_address, sign_digest};
use crate::transport::http::HttpClient;
use crate::ffi::types::truncated;
use k256::ecdsa::SigningKey;
use rand_core::{OsRng, RngCore};
use std::ffi::c_char;
use std::path::Path;
use zeroize::Zeroizing;

/// The venue caps an agent's validity at 180 days.
const AGENT_LIFETIME_MS: u64 = 180 * 24 * 60 * 60 * 1000;

pub struct PcSetup {
    mainnet: bool,
    agent_key: SigningKey,
    agent_address: [u8; 20],
    /// Shown by the venue next to the agent; it accepts 1 to 16 characters.
    agent_name: String,
    valid_until_ms: u64,
    /// One timestamp serves as the approval's nonce and the envelope's.
    nonce: u64,
    /// The approval signature and the master address it recovers to.
    approval: Option<([u8; 65], [u8; 20])>,
    submitted: bool,
    last_error: String,
}

impl PcSetup {
    fn new(mainnet: bool) -> Self {
        let (agent_key, agent_address) = agent::generate();
        let mut id = [0u8; 4];
        OsRng.fill_bytes(&mut id);
        let now = now_ms();
        Self {
            mainnet,
            agent_key,
            agent_address,
            agent_name: format!("parsec-{}", hex::encode(id)),
            valid_until_ms: now + AGENT_LIFETIME_MS,
            nonce: now,
            approval: None,
            submitted: false,
            last_error: String::new(),
        }
    }

    /// The name as signed: the " valid_until <ms>" suffix is how the venue is told when to
    /// expire the agent.
    fn signed_agent_name(&self) -> String {
        format!("{} valid_until {}", self.agent_name, self.valid_until_ms)
    }

    /// (`hyperliquidChain`, `signatureChainId`): Arbitrum One or Arbitrum Sepolia.
    fn chain(&self) -> (&'static str, u64) {
        if self.mainnet {
            ("Mainnet", 0xa4b1)
        } else {
            ("Testnet", 0x66eee)
        }
    }

    fn sign_with_master(&mut self, key_hex: &str) -> Result<(), String> {
        let text = key_hex.trim();
        let mut raw = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(text.strip_prefix("0x").unwrap_or(text), &mut *raw)
            .map_err(|_| "the private key must be 64 hex characters")?;
        let master = SigningKey::from_slice(&*raw).map_err(|_| "that is not a valid private key")?;
        let (chain, chain_id) = self.chain();
        let digest =
            approve_agent_digest(chain_id, chain, &self.agent_address, &self.signed_agent_name(), self.nonce);
        let signature = sign_digest(&master, &digest);
        // Recovering from the signature is what names the account being connected.
        let address = recover_address(&digest, &signature).ok_or("the approval did not verify")?;
        self.approval = Some((signature, address));
        Ok(())
    }

    fn submit(&mut self) -> Result<(), String> {
        let (signature, _) = self.approval.ok_or("the approval is not signed yet")?;
        let (chain, chain_id) = self.chain();
        let body = SignedActionBody {
            action: ApproveAgentAction {
                typ: "approveAgent",
                hyperliquid_chain: chain,
                signature_chain_id: format!("0x{chain_id:x}"),
                agent_address: format_address(&self.agent_address),
                agent_name: self.signed_agent_name(),
                nonce: self.nonce,
            },
            nonce: self.nonce,
            signature: SignatureWire::new(&signature),
            vault_address: None,
        };
        let body = serde_json::to_value(&body).map_err(|e| e.to_string())?;
        let http = HttpClient::new(self.mainnet).map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let response = runtime
            .block_on(http.post("/exchange", &body))
            .map_err(|e| format!("the approval request failed: {e}"))?;
        if string(&response, "status") != Some("ok") {
            // The venue's own sentence says what to fix; pass it on verbatim.
            return Err(string(&response, "response").map_or_else(|| response.to_string(), str::to_owned));
        }
        self.submitted = true;
        Ok(())
    }

    fn write_keystore(&mut self, passphrase: &str, path: &str) -> Result<(), String> {
        let (_, master) = self
            .approval
            .filter(|_| self.submitted)
            .ok_or("the agent has not been approved yet, so there is nothing safe to store")?;
        if passphrase.is_empty() {
            return Err("the passphrase must not be empty".to_string());
        }
        // Refused before sealing, so saying no does not cost an Argon2id run.
        if Path::new(path).exists() {
            return Err(format!("{path} already exists; reset the account before connecting again"));
        }
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&self.agent_key.to_bytes());
        let keystore = Keystore::seal(
            if self.mainnet { "mainnet" } else { "testnet" },
            format_address(&master),
            format_address(&self.agent_address),
            self.agent_name.clone(),
            self.valid_until_ms,
            now_ms(),
            &key,
            passphrase,
        )
        .map_err(|e| format!("could not encrypt the keystore: {e}"))?;
        let text = serde_json::to_string_pretty(&keystore).map_err(|e| e.to_string())?;
        write_private_file(Path::new(path), &text).map_err(|e| format!("could not write {path}: {e}"))
    }
}

/// Creates `path` readable by the owner only (0600, parent directory 0700), never
/// overwriting, and flushed to disk before returning.
fn write_private_file(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty() && !dir.exists()) {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Runs one step on a handle, recording a failure's message for `pc_setup_last_error`.
unsafe fn step(setup: *mut PcSetup, run: impl FnOnce(&mut PcSetup) -> Result<(), String>) -> i32 {
    guard(-1, || {
        let Some(setup) = (unsafe { setup.as_mut() }) else { return -1 };
        match run(setup) {
            Ok(()) => 0,
            Err(message) => {
                setup.last_error = message;
                -1
            }
        }
    })
}

/// Starts onboarding with a freshly generated agent wallet. Free with `pc_setup_free`.
#[no_mangle]
pub extern "C" fn pc_setup_begin(mainnet: bool) -> *mut PcSetup {
    guard(std::ptr::null_mut(), || Box::into_raw(Box::new(PcSetup::new(mainnet))))
}

/// # Safety
/// `setup` is null or came from `pc_setup_begin` and is not used again.
#[no_mangle]
pub unsafe extern "C" fn pc_setup_free(setup: *mut PcSetup) {
    if !setup.is_null() {
        guard((), || drop(unsafe { Box::from_raw(setup) }));
    }
}

/// # Safety
/// `setup` is null or live; `out` is null or has room for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn pc_setup_last_error(setup: *mut PcSetup, out: *mut c_char, cap: u32) -> i32 {
    guard(-1, || {
        let Some(setup) = (unsafe { setup.as_ref() }) else { return -1 };
        unsafe { write_c_string(truncated(&setup.last_error, (cap as usize).saturating_sub(1)), out, cap) }
    })
}

/// Signs the approval with the account's own key (hex, with or without 0x). The buffer is
/// wiped before this returns on every path; the key is never stored and never sent.
///
/// # Safety
/// `setup` is null or live; `master_sk_hex` is null or a writable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pc_setup_sign_with_master(setup: *mut PcSetup, master_sk_hex: *mut c_char) -> i32 {
    let result = unsafe {
        step(setup, |setup| {
            setup.sign_with_master(c_str(master_sk_hex).ok_or("no private key was supplied")?)
        })
    };
    unsafe { wipe(master_sk_hex) };
    result
}

/// Posts the signed approval. Blocks for one network round trip.
///
/// # Safety
/// `setup` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_setup_submit(setup: *mut PcSetup) -> i32 {
    unsafe { step(setup, PcSetup::submit) }
}

/// Encrypts the approved agent key under `passphrase` and writes it to `path`. Refuses
/// before approval, with an empty passphrase, or if the file exists.
///
/// # Safety
/// `setup` is null or live; `passphrase` and `path` are null or NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn pc_setup_write_keystore(
    setup: *mut PcSetup,
    passphrase: *const c_char,
    path: *const c_char,
) -> i32 {
    unsafe {
        step(setup, |setup| match (c_str(passphrase), c_str(path)) {
            (Some(passphrase), Some(path)) => setup.write_keystore(passphrase, path),
            _ => Err("a passphrase and a path are required".to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signer::address_from_verifying_key;
    use std::ffi::CString;
    use std::os::unix::fs::PermissionsExt;

    fn buffer(text: &str) -> Vec<c_char> {
        CString::new(text).unwrap().into_bytes_with_nul().into_iter().map(|b| b as c_char).collect()
    }

    fn last_error(setup: *mut PcSetup) -> String {
        let mut out = [0 as c_char; 256];
        assert!(unsafe { pc_setup_last_error(setup, out.as_mut_ptr(), 256) } >= 0);
        unsafe { c_str(out.as_ptr()) }.unwrap().to_string()
    }

    #[test]
    fn every_handle_gets_a_fresh_agent_with_a_name_and_lifetime_the_venue_accepts() {
        let handles: Vec<PcSetup> = (0..8).map(|_| PcSetup::new(false)).collect();
        let addresses: std::collections::HashSet<[u8; 20]> = handles.iter().map(|h| h.agent_address).collect();
        assert_eq!(addresses.len(), handles.len(), "an agent address was reused");
        for handle in &handles {
            assert!((1..=16).contains(&handle.agent_name.len()), "{:?}", handle.agent_name);
            assert_eq!(handle.valid_until_ms, handle.nonce + AGENT_LIFETIME_MS);
            let suffix = format!(" valid_until {}", handle.valid_until_ms);
            assert!(handle.signed_agent_name().ends_with(&suffix));
        }
    }

    #[test]
    fn the_master_key_buffer_is_wiped_on_success_and_on_failure() {
        let setup = pc_setup_begin(false);
        let master = SigningKey::from_slice(&[5u8; 32]).unwrap();
        for text in [hex::encode([5u8; 32]), format!("  0x{}\n", hex::encode([5u8; 32]))] {
            let mut key = buffer(&text);
            assert_eq!(unsafe { pc_setup_sign_with_master(setup, key.as_mut_ptr()) }, 0);
            assert!(key.iter().all(|c| *c == 0), "the key was left in the caller's buffer");
            let (_, recovered) = unsafe { &*setup }.approval.unwrap();
            assert_eq!(recovered, address_from_verifying_key(master.verifying_key()));
        }
        for bad in ["not-a-key", "0x1234", &"0".repeat(64)] {
            let mut key = buffer(bad);
            assert_eq!(unsafe { pc_setup_sign_with_master(setup, key.as_mut_ptr()) }, -1);
            assert!(key.iter().all(|c| *c == 0), "the buffer survived a failure");
            assert!(last_error(setup).contains("private key"));
        }
        assert_eq!(unsafe { pc_setup_sign_with_master(setup, std::ptr::null_mut()) }, -1);
        unsafe { pc_setup_free(setup) };
    }

    #[test]
    fn the_keystore_is_written_only_after_approval_privately_and_never_over_a_file() {
        let dir = std::env::temp_dir().join(format!("parsec-setup-{}-{}", std::process::id(), now_ms()));
        let path = dir.join("keystore-testnet.json");
        let (c_path, pass) = (CString::new(path.to_str().unwrap()).unwrap(), CString::new("a passphrase").unwrap());
        let write = |setup, pass: &CString| unsafe { pc_setup_write_keystore(setup, pass.as_ptr(), c_path.as_ptr()) };

        let setup = pc_setup_begin(false);
        let mut key = buffer(&hex::encode([13u8; 32]));
        assert_eq!(unsafe { pc_setup_sign_with_master(setup, key.as_mut_ptr()) }, 0);
        assert_eq!(write(setup, &pass), -1, "signed but not yet approved by the venue");
        assert!(last_error(setup).contains("not been approved"));
        assert!(!dir.exists());

        // Stand in for a successful `pc_setup_submit`, which needs the venue.
        unsafe { &mut *setup }.submitted = true;
        assert_eq!(write(setup, &CString::new("").unwrap()), -1);
        assert_eq!(write(setup, &pass), 0);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(write(setup, &pass), -1);
        assert!(last_error(setup).contains("already exists"));

        // What was stored is the approved agent, bound to the account that signed.
        let keystore = Keystore::read(path.to_str().unwrap()).unwrap();
        let master = SigningKey::from_slice(&[13u8; 32]).unwrap();
        assert_eq!(keystore.master_address, format_address(&address_from_verifying_key(master.verifying_key())));
        assert_eq!((keystore.network.as_str(), keystore.valid_until_ms), ("testnet", unsafe { &*setup }.valid_until_ms));
        let secret = keystore.open("a passphrase").unwrap();
        let agent = SigningKey::from_slice(secret.as_bytes()).unwrap();
        assert_eq!(address_from_verifying_key(agent.verifying_key()), unsafe { &*setup }.agent_address);
        assert!(crate::ffi::unlock_keystore(false, path.to_str().unwrap(), "a passphrase").is_ok());

        unsafe { pc_setup_free(setup) };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
