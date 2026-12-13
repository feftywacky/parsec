//! The agent key at rest: Argon2id-derived key, XChaCha20-Poly1305, with the cleartext header
//! bound in as associated data so no field (network, addresses, expiry, KDF cost) can be
//! edited without failing the unlock. The JSON layout is a file format -- change it only
//! with a new `version`.
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{compiler_fence, Ordering};
use thiserror::Error;
use zeroize::Zeroizing;

/// Argon2id cost written into new keystores, as (memory KiB, passes, lanes): libsodium's
/// SENSITIVE tier, about 3.5 s per unlock. Deliberately expensive -- this key moves money and
/// is unlocked once per session. Existing files are opened with the cost stored in the file,
/// so raising this never strands an old keystore.
#[cfg(not(test))]
const KDF_COST: (u32, u32, u32) = (1_048_576, 4, 1);
/// Unit tests seal with a token cost so the suite does not spend seconds per keystore.
#[cfg(test)]
const KDF_COST: (u32, u32, u32) = (8192, 1, 1);

#[derive(Debug, Error)]
pub enum KeystoreError {
    #[error("invalid keystore")]
    Invalid,
    /// A wrong passphrase and a tampered file are the same AEAD tag failure; they cannot be
    /// told apart and there is no notion of a passphrase being "close".
    #[error("wrong passphrase or corrupted keystore")]
    Decrypt,
    #[error("crypto failure")]
    Crypto,
}

/// The decrypted agent key: `mlock`ed while it lives, wiped on drop. It has no C layout, so
/// it cannot cross the FFI boundary, and its `Debug` output is redacted.
pub struct SecretKey {
    bytes: Box<[u8; 32]>,
}

impl SecretKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        let bytes = Box::new(bytes);
        // SAFETY: the box owns these 32 bytes at a stable heap address until drop.
        unsafe { libc::mlock(bytes.as_ptr().cast(), 32) };
        Self { bytes }
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        // Volatile writes plus a fence: a plain zeroing of memory about to be freed is a
        // dead store the optimiser is entitled to delete.
        for byte in self.bytes.iter_mut() {
            // SAFETY: `byte` is a live exclusive reference.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
        compiler_fence(Ordering::SeqCst);
        // SAFETY: the same pointer and length that `new` locked.
        unsafe { libc::munlock(self.bytes.as_ptr().cast(), 32) };
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kdf {
    pub name: String,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cipher {
    pub name: String,
    pub nonce: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keystore {
    pub version: u32,
    pub network: String,
    pub master_address: String,
    pub agent_address: String,
    pub agent_name: String,
    pub valid_until_ms: u64,
    pub created_ms: u64,
    pub kdf: Kdf,
    pub cipher: Cipher,
    pub ciphertext: String,
}

impl Keystore {
    /// Reads the header of the keystore at `path`; no passphrase is needed for that.
    pub fn read(path: &str) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    /// The header fields the ciphertext is bound to.
    fn aad(&self) -> Vec<u8> {
        format!(
            "{}|{}|{}|{}|{}|{}:{}:{}:{}|{}",
            self.version,
            self.network,
            self.master_address.to_lowercase(),
            self.agent_address.to_lowercase(),
            self.valid_until_ms,
            self.kdf.name,
            self.kdf.m_cost_kib,
            self.kdf.t_cost,
            self.kdf.p_cost,
            self.cipher.name
        )
        .into_bytes()
    }

    fn cipher(&self, passphrase: &str) -> Result<XChaCha20Poly1305, KeystoreError> {
        let salt = B64.decode(&self.kdf.salt).map_err(|_| KeystoreError::Invalid)?;
        let params = Params::new(self.kdf.m_cost_kib, self.kdf.t_cost, self.kdf.p_cost, Some(32))
            .map_err(|_| KeystoreError::Invalid)?;
        if salt.len() != 16 {
            return Err(KeystoreError::Invalid);
        }
        let mut derived = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), &salt, &mut *derived)
            .map_err(|_| KeystoreError::Crypto)?;
        XChaCha20Poly1305::new_from_slice(&*derived).map_err(|_| KeystoreError::Crypto)
    }

    /// Encrypts `key` under `passphrase` with a fresh salt and nonce.
    #[allow(clippy::too_many_arguments)]
    pub fn seal(
        network: &str,
        master_address: String,
        agent_address: String,
        agent_name: String,
        valid_until_ms: u64,
        created_ms: u64,
        key: &[u8; 32],
        passphrase: &str,
    ) -> Result<Self, KeystoreError> {
        let (mut salt, mut nonce) = ([0u8; 16], [0u8; 24]);
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut nonce);
        let mut keystore = Self {
            version: 1,
            network: network.to_string(),
            master_address,
            agent_address,
            agent_name,
            valid_until_ms,
            created_ms,
            kdf: Kdf {
                name: "argon2id".into(),
                m_cost_kib: KDF_COST.0,
                t_cost: KDF_COST.1,
                p_cost: KDF_COST.2,
                salt: B64.encode(salt),
            },
            cipher: Cipher {
                name: "xchacha20poly1305".into(),
                nonce: B64.encode(nonce),
            },
            ciphertext: String::new(),
        };
        let payload = Payload {
            msg: key,
            aad: &keystore.aad(),
        };
        let sealed = keystore
            .cipher(passphrase)?
            .encrypt(XNonce::from_slice(&nonce), payload)
            .map_err(|_| KeystoreError::Crypto)?;
        keystore.ciphertext = B64.encode(sealed);
        Ok(keystore)
    }

    /// Decrypts the agent key, using the KDF cost recorded in the file.
    pub fn open(&self, passphrase: &str) -> Result<SecretKey, KeystoreError> {
        let nonce = B64.decode(&self.cipher.nonce).map_err(|_| KeystoreError::Invalid)?;
        let sealed = B64.decode(&self.ciphertext).map_err(|_| KeystoreError::Invalid)?;
        if self.version != 1
            || self.kdf.name != "argon2id"
            || self.cipher.name != "xchacha20poly1305"
            || nonce.len() != 24
        {
            return Err(KeystoreError::Invalid);
        }
        let payload = Payload {
            msg: &sealed,
            aad: &self.aad(),
        };
        let plain = Zeroizing::new(
            self.cipher(passphrase)?
                .decrypt(XNonce::from_slice(&nonce), payload)
                .map_err(|_| KeystoreError::Decrypt)?,
        );
        let key: [u8; 32] = plain.as_slice().try_into().map_err(|_| KeystoreError::Invalid)?;
        Ok(SecretKey::new(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(passphrase: &str) -> Keystore {
        Keystore::seal("testnet", "0xAA".into(), "0xbb".into(), "parsec".into(), 1, 2, &[7; 32], passphrase)
            .unwrap()
    }

    #[test]
    fn round_trips_with_the_cost_recorded_in_the_file() {
        let keystore = sealed("pass");
        assert_eq!(keystore.open("pass").unwrap().as_bytes(), &[7; 32]);
        assert_eq!((keystore.kdf.m_cost_kib, keystore.kdf.t_cost), (8192, 1));
        // Address case is not part of the binding; everything else below is.
        let mut recased = keystore.clone();
        recased.master_address = "0xaa".into();
        assert!(recased.open("pass").is_ok());
        assert_eq!(format!("{:?}", keystore.open("pass").unwrap()), "SecretKey(<redacted>)");
    }

    #[test]
    fn editing_any_bound_header_field_fails_the_unlock() {
        let keystore = sealed("pass");
        let edits: [fn(&mut Keystore); 5] = [
            |k| k.network = "mainnet".into(),
            |k| k.master_address = "0xdeadbeef".into(),
            |k| k.agent_address = "0xdeadbeef".into(),
            |k| k.valid_until_ms += 1,
            |k| k.kdf.t_cost += 1,
        ];
        for edit in edits {
            let mut tampered = keystore.clone();
            edit(&mut tampered);
            assert!(matches!(tampered.open("pass"), Err(KeystoreError::Decrypt)));
        }
    }

    #[test]
    fn a_wrong_passphrase_and_a_corrupted_file_fail_identically() {
        let keystore = sealed("correct horse battery staple");
        assert!(matches!(keystore.open("not the passphrase"), Err(KeystoreError::Decrypt)));
        let mut corrupted = keystore.clone();
        corrupted.ciphertext = B64.encode([0u8; 48]);
        assert!(matches!(corrupted.open("correct horse battery staple"), Err(KeystoreError::Decrypt)));
    }

    #[test]
    fn a_malformed_file_is_rejected_without_panicking() {
        let keystore = sealed("pass");
        let breakers: [fn(&mut Keystore); 4] = [
            |k| k.cipher.nonce = B64.encode([0u8; 12]),
            |k| k.kdf.salt = "not base64!".into(),
            |k| k.version = 2,
            |k| k.kdf.m_cost_kib = 0,
        ];
        for breaker in breakers {
            let mut broken = keystore.clone();
            breaker(&mut broken);
            assert!(matches!(broken.open("pass"), Err(KeystoreError::Invalid)));
        }
    }
}
