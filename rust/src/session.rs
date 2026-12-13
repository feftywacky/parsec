//! An unlocked trading session: the agent key, the master address it trades for, and the
//! nonce source. `sign_action` turns an action struct into the exact `/exchange` body.
use crate::signer::keystore::SecretKey;
use crate::signer::l1;
use k256::ecdsa::SigningKey;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

/// Millisecond nonces, strictly increasing for the life of the session. The venue keeps each
/// signer's 100 highest nonces and requires a new one to exceed the smallest of them and to
/// sit within (T - 2 days, T + 1 day); wall-clock milliseconds, bumped on collision, satisfy
/// both.
#[derive(Debug, Default)]
pub struct NonceAllocator(AtomicU64);

impl NonceAllocator {
    pub fn next(&self, now_ms: u64) -> u64 {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let next = now_ms.max(current.saturating_add(1));
            match self.0.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return next,
                Err(seen) => current = seen,
            }
        }
    }
}

/// The `{"action", "nonce", "signature", "vaultAddress"}` envelope `/exchange` expects.
#[derive(Serialize)]
pub struct SignedActionBody<A: Serialize> {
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
        Self {
            r: format!("0x{}", hex::encode(&sig[..32])),
            s: format!("0x{}", hex::encode(&sig[32..64])),
            v: sig[64],
        }
    }
}

#[derive(Debug)]
pub struct Session {
    mainnet: bool,
    /// The account that holds the funds. Every `/info` query uses this address -- never the
    /// agent's, which owns nothing and would read back as an empty account.
    master: [u8; 20],
    agent_secret: SecretKey,
    nonces: NonceAllocator,
}

impl Session {
    pub fn new(mainnet: bool, master: [u8; 20], agent_secret: SecretKey) -> Self {
        Self {
            mainnet,
            master,
            agent_secret,
            nonces: NonceAllocator::default(),
        }
    }

    /// The master address as the lowercase `0x...` string `/info` queries take.
    pub fn master_address(&self) -> String {
        crate::signer::format_address(&self.master)
    }

    /// Signs `action` with the agent key. Consumes a nonce, so the result should be sent.
    pub fn sign_action<A: Serialize>(&self, action: A, now_ms: u64) -> SignedActionBody<A> {
        let nonce = self.nonces.next(now_ms);
        let hash = l1::action_hash(&action, nonce);
        // Rebuilt per call so the scalar only ever rests in the mlock'd `SecretKey`.
        let key = SigningKey::from_slice(self.agent_secret.as_bytes())
            .expect("the keystore only stores a validated secp256k1 scalar");
        let signature = l1::sign_l1_action(&key, &hash, self.mainnet);
        SignedActionBody {
            action,
            nonce,
            signature: SignatureWire::new(&signature),
            vault_address: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::exchange::{grouping, limit_order, OrderAction};
    use crate::signer::{address_from_verifying_key, l1, recover_address};

    #[test]
    fn nonces_strictly_increase_even_when_the_clock_stalls_or_steps_back() {
        let nonces = NonceAllocator::default();
        let mut previous = 0;
        for now in [100, 100, 100, 50, 200, 200] {
            let nonce = nonces.next(now);
            assert!(nonce > previous && nonce >= now);
            previous = nonce;
        }
    }

    #[test]
    fn a_signed_action_recovers_to_the_agent_and_serialises_the_envelope() {
        let key = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let agent = address_from_verifying_key(key.verifying_key());
        let session = Session::new(false, [0x11; 20], SecretKey::new([7u8; 32]));
        let action = || OrderAction {
            typ: "order",
            orders: vec![limit_order(1, true, 180_000_000_000, 2_000_000, false, 0, [0; 16])],
            grouping: grouping::NA,
        };
        let body = session.sign_action(action(), 1_690_393_044_548);
        assert_eq!(body.nonce, 1_690_393_044_548);

        let mut sig = [0u8; 65];
        hex::decode_to_slice(&body.signature.r[2..], &mut sig[..32]).unwrap();
        hex::decode_to_slice(&body.signature.s[2..], &mut sig[32..64]).unwrap();
        sig[64] = body.signature.v;
        let digest = l1::signing_digest(&l1::action_hash(&action(), body.nonce), false);
        assert_eq!(recover_address(&digest, &sig).unwrap(), agent);

        let json = serde_json::to_value(&body).unwrap();
        assert!(json["vaultAddress"].is_null());
        assert_eq!(json["action"]["type"], "order");
        assert_eq!(session.master_address(), format!("0x{}", "11".repeat(20)));
    }
}
