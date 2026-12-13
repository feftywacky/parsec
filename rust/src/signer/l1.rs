//! L1 ("phantom agent") signing for trading actions: the action is msgpack-hashed with its
//! nonce, and the agent key signs an EIP-712 `Agent` struct that commits to that hash.
use super::{eip712_digest, keccak, sign_digest};
use k256::ecdsa::SigningKey;
use serde::Serialize;

/// `keccak256(msgpack(action) || nonce_be || 0x00)`; the trailing byte says "no vault".
pub fn action_hash<T: Serialize>(action: &T, nonce: u64) -> [u8; 32] {
    let mut bytes = rmp_serde::to_vec_named(action).expect("actions are plain serializable data");
    bytes.extend_from_slice(&nonce.to_be_bytes());
    bytes.push(0);
    keccak(&bytes)
}

/// The digest actually signed. `source` is "a" on mainnet and "b" on testnet, so a signature
/// made for one network cannot be replayed on the other; the chain id is always 1337.
pub fn signing_digest(connection_id: &[u8; 32], mainnet: bool) -> [u8; 32] {
    let source: &[u8] = if mainnet { b"a" } else { b"b" };
    let agent = [
        keccak(b"Agent(string source,bytes32 connectionId)"),
        keccak(source),
        *connection_id,
    ]
    .concat();
    eip712_digest("Exchange", 1337, keccak(&agent))
}

pub fn sign_l1_action(key: &SigningKey, connection_id: &[u8; 32], mainnet: bool) -> [u8; 65] {
    sign_digest(key, &signing_digest(connection_id, mainnet))
}
