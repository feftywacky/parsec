//! `POST /exchange` action bodies as explicitly ordered structs -- never a map or a
//! `serde_json::Value`. The action hash commits to msgpack field order, so a reordered or
//! key-sorted action signs as the wrong address; tests/signing_vectors.rs pins every shape.
use super::decimal::scaled_to_string;
use serde::Serialize;

#[derive(Serialize)]
pub struct Limit {
    pub tif: &'static str,
}

#[derive(Serialize)]
pub struct Trigger {
    #[serde(rename = "isMarket")]
    pub is_market: bool,
    #[serde(rename = "triggerPx")]
    pub trigger_px: String,
    pub tpsl: &'static str,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum OrderType {
    Limit { limit: Limit },
    Trigger { trigger: Trigger },
}

#[derive(Serialize)]
pub struct OrderWire {
    pub a: u32,
    pub b: bool,
    pub p: String,
    pub s: String,
    pub r: bool,
    pub t: OrderType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c: Option<String>,
}

pub mod grouping {
    pub const NA: &str = "na";
    pub const NORMAL_TPSL: &str = "normalTpsl";
    pub const POSITION_TPSL: &str = "positionTpsl";
}

#[derive(Serialize)]
pub struct OrderAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub orders: Vec<OrderWire>,
    pub grouping: &'static str,
}

#[derive(Serialize)]
pub struct Cancel {
    pub a: u32,
    pub o: u64,
}

#[derive(Serialize)]
pub struct CancelAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub cancels: Vec<Cancel>,
}

#[derive(Serialize)]
pub struct LeverageAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub asset: u32,
    #[serde(rename = "isCross")]
    pub is_cross: bool,
    pub leverage: u32,
}

/// Posted through the same envelope as the actions above, but signed by the master key as
/// EIP-712 typed data (`signer::agent`) rather than hashed as msgpack.
#[derive(Serialize)]
pub struct ApproveAgentAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    #[serde(rename = "hyperliquidChain")]
    pub hyperliquid_chain: &'static str,
    #[serde(rename = "signatureChainId")]
    pub signature_chain_id: String,
    #[serde(rename = "agentAddress")]
    pub agent_address: String,
    #[serde(rename = "agentName")]
    pub agent_name: String,
    pub nonce: u64,
}

/// `PC_TIF_*` -> wire string.
fn tif_str(tif: u8) -> &'static str {
    match tif {
        1 => "Ioc",
        2 => "Alo",
        _ => "Gtc",
    }
}

/// An all-zero cloid means "none" and is omitted.
fn cloid_string(cloid: [u8; 16]) -> Option<String> {
    (cloid != [0; 16]).then(|| format!("0x{}", hex::encode(cloid)))
}

pub fn limit_order(
    asset: u32,
    is_buy: bool,
    price: i64,
    size: i64,
    reduce_only: bool,
    tif: u8,
    cloid: [u8; 16],
) -> OrderWire {
    OrderWire {
        a: asset,
        b: is_buy,
        p: scaled_to_string(price),
        s: scaled_to_string(size),
        r: reduce_only,
        t: OrderType::Limit {
            limit: Limit { tif: tif_str(tif) },
        },
        c: cloid_string(cloid),
    }
}

/// `tpsl` is "tp" or "sl".
#[allow(clippy::too_many_arguments)]
pub fn trigger_order(
    asset: u32,
    is_buy: bool,
    limit_price: i64,
    trigger_price: i64,
    size: i64,
    reduce_only: bool,
    is_market: bool,
    tpsl: &'static str,
    cloid: [u8; 16],
) -> OrderWire {
    OrderWire {
        a: asset,
        b: is_buy,
        p: scaled_to_string(limit_price),
        s: scaled_to_string(size),
        r: reduce_only,
        t: OrderType::Trigger {
            trigger: Trigger {
                is_market,
                trigger_px: scaled_to_string(trigger_price),
                tpsl,
            },
        },
        c: cloid_string(cloid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloid_is_omitted_when_zero_and_hex_encoded_otherwise() {
        assert_eq!(cloid_string([0; 16]), None);
        assert_eq!(cloid_string([0xab; 16]).unwrap(), format!("0x{}", "ab".repeat(16)));
    }
}
