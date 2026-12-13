//! Signing and key custody: `l1` signs trading actions with the agent key, `agent` builds the
//! one approval the master key signs, `keystore` keeps the agent key encrypted at rest.
pub mod agent;
pub mod keystore;
pub mod l1;

use k256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use sha3::{Digest, Keccak256};

pub(crate) fn keccak(data: &[u8]) -> [u8; 32] {
    Keccak256::digest(data).into()
}

/// ABI-encodes a value of at most 32 bytes as a left-padded word.
pub(crate) fn word(value: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out[32 - value.len()..].copy_from_slice(value);
    out
}

/// `keccak256(0x1901 || domainSeparator || structHash)` for a Hyperliquid EIP-712 domain
/// (version "1", zero verifying contract).
pub(crate) fn eip712_digest(domain_name: &str, chain_id: u64, struct_hash: [u8; 32]) -> [u8; 32] {
    let domain = [
        keccak(b"EIP712Domain(string name,string version,uint256 chainId,address verifyingContract)"),
        keccak(domain_name.as_bytes()),
        keccak(b"1"),
        word(&chain_id.to_be_bytes()),
        [0u8; 32],
    ]
    .concat();
    let mut bytes = vec![0x19, 0x01];
    bytes.extend_from_slice(&keccak(&domain));
    bytes.extend_from_slice(&struct_hash);
    keccak(&bytes)
}

/// Signs a 32-byte digest, returning `r || s || v` with `v` in {27, 28}.
pub fn sign_digest(key: &SigningKey, digest: &[u8; 32]) -> [u8; 65] {
    let signature: Signature = key.sign_prehash(digest).expect("a 32-byte digest always signs");
    let recovery = RecoveryId::trial_recovery_from_prehash(key.verifying_key(), digest, &signature)
        .expect("a fresh signature is recoverable");
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&signature.to_bytes());
    out[64] = 27 + recovery.to_byte();
    out
}

/// The address that produced `sig` over `digest`, or `None` for a malformed signature.
pub fn recover_address(digest: &[u8; 32], sig: &[u8; 65]) -> Option<[u8; 20]> {
    let recovery = RecoveryId::from_byte(sig[64].wrapping_sub(27))?;
    let signature = Signature::from_slice(&sig[..64]).ok()?;
    let key = VerifyingKey::recover_from_prehash(digest, &signature, recovery).ok()?;
    key.verify_prehash(digest, &signature).ok()?;
    Some(address_from_verifying_key(&key))
}

/// The Ethereum address of a secp256k1 public key.
pub fn address_from_verifying_key(key: &VerifyingKey) -> [u8; 20] {
    let hash = keccak(&key.to_encoded_point(false).as_bytes()[1..]);
    hash[12..].try_into().expect("20 bytes")
}

pub fn parse_address(text: &str) -> Option<[u8; 20]> {
    let mut out = [0u8; 20];
    hex::decode_to_slice(text.strip_prefix("0x")?, &mut out).ok()?;
    Some(out)
}

/// Lowercase `0x...`: the venue hashes addresses as text, so case changes the signature.
pub fn format_address(bytes: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip_lowercased_and_reject_malformed_input() {
        let address = parse_address("0xABCDEF0123456789abcdef0123456789ABCDEF01").unwrap();
        assert_eq!(format_address(&address), "0xabcdef0123456789abcdef0123456789abcdef01");
        for bad in ["", "abcdef", "0x1234", "0xzz00000000000000000000000000000000000000"] {
            assert!(parse_address(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_signature_recovers_to_its_signer_and_a_bad_v_is_rejected() {
        let key = SigningKey::from_slice(&[9u8; 32]).unwrap();
        let digest = keccak(b"parsec");
        let mut sig = sign_digest(&key, &digest);
        assert_eq!(
            recover_address(&digest, &sig),
            Some(address_from_verifying_key(key.verifying_key()))
        );
        sig[64] = 99;
        assert_eq!(recover_address(&digest, &sig), None);
    }
}
