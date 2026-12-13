use super::keystore::SecretKey;
use k256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use rand_core::OsRng;
use serde::Serialize;
use sha3::{Digest, Keccak256};
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroizing;

pub fn keccak(data: &[u8]) -> [u8; 32] {
    Keccak256::digest(data).into()
}

pub fn word(value: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[32 - value.len()..].copy_from_slice(value);
    out
}

fn typed_digest(name: &str, version: &str, chain_id: u64, contract: &[u8; 20], struct_hash: [u8; 32]) -> [u8; 32] {
    let domain = [
        keccak(b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)"),
        keccak(name.as_bytes()),
        keccak(version.as_bytes()),
        word(&chain_id.to_be_bytes()),
        word(contract),
    ]
    .concat();
    keccak(&[&[0x19, 0x01][..], &keccak(&domain), &struct_hash].concat())
}

fn eip712_digest(domain_name: &str, chain_id: u64, struct_hash: [u8; 32]) -> [u8; 32] {
    typed_digest(domain_name, "1", chain_id, &[0; 20], struct_hash)
}

pub fn parse_key(text: &str) -> Result<SigningKey, &'static str> {
    let text = text.trim();
    let mut raw = Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(text.strip_prefix("0x").unwrap_or(text), &mut *raw).map_err(|_| "the private key must be 64 hex characters")?;
    SigningKey::from_slice(&*raw).map_err(|_| "that is not a valid private key")
}

pub fn sign_digest(key: &SigningKey, digest: &[u8; 32]) -> [u8; 65] {
    let signature: Signature = key.sign_prehash(digest).expect("a 32-byte digest always signs");
    let recovery = RecoveryId::trial_recovery_from_prehash(key.verifying_key(), digest, &signature)
        .expect("a fresh signature is recoverable");
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&signature.to_bytes());
    out[64] = 27 + recovery.to_byte();
    out
}

pub fn recover_address(digest: &[u8; 32], sig: &[u8; 65]) -> Option<[u8; 20]> {
    let recovery = RecoveryId::from_byte(sig[64].wrapping_sub(27))?;
    let signature = Signature::from_slice(&sig[..64]).ok()?;
    let key = VerifyingKey::recover_from_prehash(digest, &signature, recovery).ok()?;
    key.verify_prehash(digest, &signature).ok()?;
    Some(address_of(&key))
}

pub fn address_of(key: &VerifyingKey) -> [u8; 20] {
    keccak(&key.to_encoded_point(false).as_bytes()[1..])[12..].try_into().expect("20 bytes")
}

pub fn parse_address(text: &str) -> Option<[u8; 20]> {
    let mut out = [0u8; 20];
    hex::decode_to_slice(text.strip_prefix("0x")?, &mut out).ok()?;
    Some(out)
}

pub fn format_address(bytes: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// Trading actions are hashed as msgpack, which commits to field order: actions are therefore
/// ordered structs (venue/wire.rs), never maps. The agent key then signs an EIP-712 `Agent`
/// struct over that hash; source "a"/"b" binds the signature to mainnet/testnet.
pub fn action_hash<T: Serialize>(action: &T, nonce: u64) -> [u8; 32] {
    let mut bytes = rmp_serde::to_vec_named(action).expect("actions are plain data");
    bytes.extend_from_slice(&nonce.to_be_bytes());
    bytes.push(0);
    keccak(&bytes)
}

pub fn l1_digest(connection_id: &[u8; 32], mainnet: bool) -> [u8; 32] {
    let source: &[u8] = if mainnet { b"a" } else { b"b" };
    let agent = [keccak(b"Agent(string source,bytes32 connectionId)"), keccak(source), *connection_id].concat();
    eip712_digest("Exchange", 1337, keccak(&agent))
}

pub fn sign_l1(key: &SigningKey, connection_id: &[u8; 32], mainnet: bool) -> [u8; 65] {
    sign_digest(key, &l1_digest(connection_id, mainnet))
}

/// The account's own key signs only what the user starts by hand: approving an agent wallet, one
/// withdrawal, one deposit. It is held for that one operation, then dropped; never stored or sent.
pub fn approve_agent_digest(chain_id: u64, chain: &str, agent: &[u8; 20], agent_name: &str, nonce: u64) -> [u8; 32] {
    let fields = [
        keccak(b"HyperliquidTransaction:ApproveAgent(string hyperliquidChain,address agentAddress,string agentName,uint64 nonce)"),
        keccak(chain.as_bytes()),
        word(agent),
        keccak(agent_name.as_bytes()),
        word(&nonce.to_be_bytes()),
    ]
    .concat();
    eip712_digest("HyperliquidSignTransaction", chain_id, keccak(&fields))
}

pub fn withdraw_digest(chain_id: u64, chain: &str, destination: &str, amount: &str, time: u64) -> [u8; 32] {
    let fields = [
        keccak(b"HyperliquidTransaction:Withdraw(string hyperliquidChain,string destination,string amount,uint64 time)"),
        keccak(chain.as_bytes()),
        keccak(destination.as_bytes()),
        keccak(amount.as_bytes()),
        word(&time.to_be_bytes()),
    ]
    .concat();
    eip712_digest("HyperliquidSignTransaction", chain_id, keccak(&fields))
}

pub struct Authorization<'a> {
    pub chain_id: u64,
    pub token: &'a [u8; 20],
    pub from: &'a [u8; 20],
    pub to: &'a [u8; 20],
    pub value: u64,
    pub valid_after: u64,
    pub valid_before: u64,
    pub nonce: &'a [u8; 32],
}

pub fn receive_authorization_digest(a: &Authorization) -> [u8; 32] {
    let fields = [
        keccak(b"ReceiveWithAuthorization(address from,address to,uint256 value,uint256 validAfter,uint256 validBefore,bytes32 nonce)"),
        word(a.from),
        word(a.to),
        word(&a.value.to_be_bytes()),
        word(&a.valid_after.to_be_bytes()),
        word(&a.valid_before.to_be_bytes()),
        *a.nonce,
    ]
    .concat();
    typed_digest("USD Coin", "2", a.chain_id, a.token, keccak(&fields))
}

pub fn new_agent() -> (SigningKey, [u8; 20]) {
    let key = SigningKey::random(&mut OsRng);
    let address = address_of(key.verifying_key());
    (key, address)
}

#[derive(Serialize)]
pub struct SignedAction<A: Serialize> {
    pub action: A,
    pub nonce: u64,
    pub signature: SignatureWire,
    #[serde(rename = "vaultAddress")]
    pub vault_address: Option<String>,
}

#[derive(Serialize)]
pub struct SignatureWire {
    pub r: String,
    pub s: String,
    pub v: u8,
}

impl SignatureWire {
    pub fn new(sig: &[u8; 65]) -> Self {
        Self { r: format!("0x{}", hex::encode(&sig[..32])), s: format!("0x{}", hex::encode(&sig[32..64])), v: sig[64] }
    }
}

/// An unlocked account. `/info` queries always use the master address: the agent owns nothing.
#[derive(Debug)]
pub struct Session {
    mainnet: bool,
    master: [u8; 20],
    agent: SecretKey,
    last_nonce: AtomicU64,
}

impl Session {
    pub fn new(mainnet: bool, master: [u8; 20], agent: SecretKey) -> Self {
        Self { mainnet, master, agent, last_nonce: AtomicU64::new(0) }
    }

    pub fn master_address(&self) -> String {
        format_address(&self.master)
    }

    pub fn master(&self) -> [u8; 20] {
        self.master
    }

    pub fn next_nonce(&self, now_ms: u64) -> u64 {
        let mut current = self.last_nonce.load(Ordering::Relaxed);
        loop {
            let next = now_ms.max(current + 1);
            match self.last_nonce.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return next,
                Err(seen) => current = seen,
            }
        }
    }

    pub fn sign<A: Serialize>(&self, action: A, now_ms: u64) -> SignedAction<A> {
        let nonce = self.next_nonce(now_ms);
        let key = SigningKey::from_slice(self.agent.as_bytes()).expect("the keystore holds a valid scalar");
        let signature = sign_l1(&key, &action_hash(&action, nonce), self.mainnet);
        SignedAction { action, nonce, signature: SignatureWire::new(&signature), vault_address: None }
    }
}
