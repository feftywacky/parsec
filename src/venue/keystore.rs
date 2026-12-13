//! The agent key at rest: Argon2id + XChaCha20-Poly1305, with every cleartext header field
//! bound in as associated data. Only the agent key is ever stored; the account's own key signs
//! one approval and is dropped. The JSON layout is a file format: change it only with `version`.
use super::sign::{Session, parse_address};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{Ordering, compiler_fence};
use zeroize::Zeroizing;

#[cfg(not(test))]
const KDF_COST: (u32, u32, u32) = (1_048_576, 4, 1);
#[cfg(test)]
const KDF_COST: (u32, u32, u32) = (8192, 1, 1);

pub const WRONG_PASSPHRASE: &str = "wrong passphrase or corrupted keystore";
const INVALID: &str = "invalid keystore";

/// mlock'd while alive and wiped with volatile writes on drop.
pub struct SecretKey(Box<[u8; 32]>);

impl SecretKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        let bytes = Box::new(bytes);
        unsafe { libc::mlock(bytes.as_ptr().cast(), 32) };
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(<redacted>)")
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        for byte in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
        compiler_fence(Ordering::SeqCst);
        unsafe { libc::munlock(self.0.as_ptr().cast(), 32) };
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
    pub fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    fn aad(&self) -> Vec<u8> {
        let (k, c) = (&self.kdf, &self.cipher);
        format!(
            "{}|{}|{}|{}|{}|{}:{}:{}:{}|{}",
            self.version,
            self.network,
            self.master_address.to_lowercase(),
            self.agent_address.to_lowercase(),
            self.valid_until_ms,
            k.name,
            k.m_cost_kib,
            k.t_cost,
            k.p_cost,
            c.name
        )
        .into_bytes()
    }

    fn cipher(&self, passphrase: &str) -> Result<XChaCha20Poly1305, &'static str> {
        let salt = B64.decode(&self.kdf.salt).map_err(|_| INVALID)?;
        let params = Params::new(self.kdf.m_cost_kib, self.kdf.t_cost, self.kdf.p_cost, Some(32)).map_err(|_| INVALID)?;
        if salt.len() != 16 {
            return Err(INVALID);
        }
        let mut derived = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), &salt, &mut *derived)
            .map_err(|_| "key derivation failed")?;
        XChaCha20Poly1305::new_from_slice(&*derived).map_err(|_| "cipher setup failed")
    }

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
    ) -> Result<Self, &'static str> {
        let (mut salt, mut nonce) = ([0u8; 16], [0u8; 24]);
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut nonce);
        let (m_cost_kib, t_cost, p_cost) = KDF_COST;
        let mut keystore = Self {
            version: 1,
            network: network.into(),
            master_address,
            agent_address,
            agent_name,
            valid_until_ms,
            created_ms,
            kdf: Kdf { name: "argon2id".into(), m_cost_kib, t_cost, p_cost, salt: B64.encode(salt) },
            cipher: Cipher { name: "xchacha20poly1305".into(), nonce: B64.encode(nonce) },
            ciphertext: String::new(),
        };
        let sealed = keystore
            .cipher(passphrase)?
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: key, aad: &keystore.aad() })
            .map_err(|_| "encryption failed")?;
        keystore.ciphertext = B64.encode(sealed);
        Ok(keystore)
    }

    pub fn open(&self, passphrase: &str) -> Result<SecretKey, &'static str> {
        let nonce = B64.decode(&self.cipher.nonce).map_err(|_| INVALID)?;
        let sealed = B64.decode(&self.ciphertext).map_err(|_| INVALID)?;
        if self.version != 1 || self.kdf.name != "argon2id" || self.cipher.name != "xchacha20poly1305" || nonce.len() != 24 {
            return Err(INVALID);
        }
        let plain = Zeroizing::new(
            self.cipher(passphrase)?
                .decrypt(XNonce::from_slice(&nonce), Payload { msg: &sealed, aad: &self.aad() })
                .map_err(|_| WRONG_PASSPHRASE)?,
        );
        Ok(SecretKey::new(plain.as_slice().try_into().map_err(|_| INVALID)?))
    }

    /// Created owner-only (0600 in a 0700 directory), never over an existing file.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty() && !dir.exists()) {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
        file.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        file.sync_all()
    }
}

pub fn unlock(mainnet: bool, path: &Path, passphrase: &str, now_ms: u64) -> Result<Session, String> {
    let keystore = Keystore::read(path).ok_or_else(|| format!("cannot read the keystore at {}", path.display()))?;
    let network = if mainnet { "mainnet" } else { "testnet" };
    if keystore.network != network {
        return Err(format!("this keystore is for {}, but parsec is running on {network}", keystore.network));
    }
    if now_ms >= keystore.valid_until_ms {
        return Err("the agent key has expired; reset the account and connect it again".into());
    }
    let master = parse_address(&keystore.master_address).ok_or("the keystore's master address is malformed")?;
    Ok(Session::new(mainnet, master, keystore.open(passphrase)?))
}

pub fn reset(path: &Path) -> Result<usize, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut targets = vec![path.to_path_buf(), dir.join("keystore-mainnet.json"), dir.join("keystore-testnet.json")];
    targets.sort();
    targets.dedup();
    let mut removed = 0;
    for target in targets {
        match std::fs::remove_file(&target) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("could not delete {}: {e}", target.display())),
        }
    }
    Ok(removed)
}
