//! Agent (API wallet) keys, and the `approveAgent` approval the master key signs once.
use super::{address_from_verifying_key, eip712_digest, keccak, word};
use k256::ecdsa::SigningKey;
use rand_core::OsRng;

/// A fresh agent keypair and its address. Always new: the venue may prune a retired agent's
/// nonce history, so reusing an address could make its old signed actions replayable.
pub fn generate() -> (SigningKey, [u8; 20]) {
    let key = SigningKey::random(&mut OsRng);
    let address = address_from_verifying_key(key.verifying_key());
    (key, address)
}

/// The EIP-712 digest of `HyperliquidTransaction:ApproveAgent`. Unlike an L1 action this is
/// signed directly, so the recovered signer is the account granting the approval.
/// `signature_chain_id` only names the chain the wallet signs on; `hyperliquid_chain`
/// ("Mainnet" / "Testnet") is what binds the approval to a network.
pub fn approve_agent_digest(
    signature_chain_id: u64,
    hyperliquid_chain: &str,
    agent: &[u8; 20],
    agent_name: &str,
    nonce: u64,
) -> [u8; 32] {
    let fields = [
        keccak(
            b"HyperliquidTransaction:ApproveAgent(string hyperliquidChain,address agentAddress,\
              string agentName,uint64 nonce)",
        ),
        keccak(hyperliquid_chain.as_bytes()),
        word(agent),
        keccak(agent_name.as_bytes()),
        word(&nonce.to_be_bytes()),
    ]
    .concat();
    eip712_digest("HyperliquidSignTransaction", signature_chain_id, keccak(&fields))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_agents_are_distinct() {
        assert_ne!(generate().1, generate().1);
    }
}
