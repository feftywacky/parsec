//! Signing vectors: the gate on everything that signs. The order, cancel and updateLeverage
//! hashes and every signature were generated with the official hyperliquid-python-sdk against
//! a well-known test key. The trigger, bracket and post-only hashes come from an independent
//! msgpack + keccak implementation that reproduces those SDK values. None of the keys here is
//! a real wallet.
use k256::ecdsa::SigningKey;
use parsec_rs::codec::decimal::scaled_to_string;
use parsec_rs::codec::exchange::{
    grouping, limit_order, trigger_order, Cancel, CancelAction, LeverageAction, Limit, OrderAction,
    OrderType, OrderWire,
};
use parsec_rs::ffi::types::{PC_TIF_ALO, PC_TIF_GTC, PC_TIF_IOC};
use parsec_rs::signer::agent::approve_agent_digest;
use parsec_rs::signer::l1::{action_hash, sign_l1_action};
use parsec_rs::signer::{parse_address, sign_digest};
use serde::Serialize;

const ORDER_HASH: &str = "b8ed9e5a4ea7b2aebdb09fd794221c2599487f6dc8d3bf8f38656ab295f36120";
const ORDER_NONCE: u64 = 1690393044548;
const NONCE: u64 = 1716531066415;

fn test_key() -> SigningKey {
    let key = hex::decode("e908f86dbb4d55ac876378565aafeabc187f6690f046459397b17d9b9a19688e").unwrap();
    SigningKey::from_slice(&key).unwrap()
}

fn order_action(orders: Vec<OrderWire>, grouping: &'static str) -> OrderAction {
    OrderAction {
        typ: "order",
        orders,
        grouping,
    }
}

/// Buy 0.02 of asset 1 at 1800, GTC: the SDK's own reference order.
fn reference_order() -> OrderWire {
    limit_order(1, true, 180_000_000_000, 2_000_000, false, PC_TIF_GTC, [0; 16])
}

fn hash<T: Serialize>(action: &T, nonce: u64) -> String {
    hex::encode(action_hash(action, nonce))
}

#[test]
fn the_order_hash_and_its_mainnet_signature_match_the_sdk() {
    let action = order_action(vec![reference_order()], grouping::NA);
    let connection_id = action_hash(&action, ORDER_NONCE);
    assert_eq!(hex::encode(connection_id), ORDER_HASH);

    let signature = sign_l1_action(&test_key(), &connection_id, true);
    assert_eq!(
        hex::encode(signature),
        "380b70e9e76181609c7d9f2ece74cf7717a0254f9d751137ffaedff685e81cc7\
         27c1e43069db58d728e996b91112aff57a24f3d9221635adc053f20aa4283ad81b"
    );
}

#[test]
fn the_same_action_signs_differently_on_mainnet_and_testnet() {
    let connection_id: [u8; 32] =
        hex::decode("de6c4037798a4434ca03cd05f00e3b803126221375cd1e7eaaaf041768be06eb")
            .unwrap()
            .try_into()
            .unwrap();
    assert_eq!(
        hex::encode(sign_l1_action(&test_key(), &connection_id, true)),
        "fa8a41f6a3fa728206df80801a83bcbfbab08649cd34d9c0bfba7c7b2f99340f\
         53a00226604567b98a1492803190d65a201d6805e5831b7044f17fd530aec7841c"
    );
    assert_eq!(
        hex::encode(sign_l1_action(&test_key(), &connection_id, false)),
        "1713c0fc661b792a50e8ffdd59b637b1ed172d9a3aa4d801d9d88646710fb74b\
         33959f4d075a7ccbec9f2374a6da21ffa4448d58d0413a0d335775f680a881431c"
    );
}

#[test]
fn cancel_and_leverage_hashes_match_the_sdk() {
    let cancel = CancelAction {
        typ: "cancel",
        cancels: vec![Cancel { a: 0, o: 77738308 }],
    };
    assert_eq!(hash(&cancel, NONCE), "58fefefde91b408ec5b5fb9ac5ea146a8973ff0cfabc11c1716fe0e2b92a4840");

    let leverage = LeverageAction {
        typ: "updateLeverage",
        asset: 0,
        is_cross: true,
        leverage: 5,
    };
    assert_eq!(hash(&leverage, NONCE), "855ba6119883575b6c91e286f50c3f77eda06ddb62d3ab6b04a6b982d222d100");
}

#[test]
fn trigger_bracket_and_post_only_orders_hash_like_the_reference() {
    // A reduce-only take-profit that converts to a market order at 3500.
    let take_profit =
        trigger_order(1, false, 350_000_000_000, 350_000_000_000, 2_000_000, true, true, "tp", [0; 16]);
    assert_eq!(
        hash(&order_action(vec![take_profit], grouping::NORMAL_TPSL), NONCE),
        "309b5f54681d10f64cde979647f49e0f4147551e3c6be379b1bd28019b88a98f"
    );

    // An IOC entry with a stop-limit child that carries a client order id.
    let entry = limit_order(4, false, 6_000_000_000_000, 1_500_000, false, PC_TIF_IOC, [0; 16]);
    let stop =
        trigger_order(4, true, 6_125_050_000_000, 6_130_000_000_000, 1_500_000, true, false, "sl", [0xab; 16]);
    assert_eq!(
        hash(&order_action(vec![entry, stop], grouping::POSITION_TPSL), NONCE),
        "6d85812a77de794e3d487d521ec13cd0eff443a3a691f499059acd57d96622d3"
    );

    let post_only = limit_order(1, true, 190_050_000_000, 2_000_000, false, PC_TIF_ALO, [0; 16]);
    assert_eq!(
        hash(&order_action(vec![post_only], grouping::NA), ORDER_NONCE),
        "5b69d0e8c2b4104d4a4020b371d3bcd7066fc908052d8566bdc57e4bec5548d0"
    );
}

/// Why actions are ordered structs: msgpack commits to key order, so the "same" action
/// through a sorted map or a reordered struct signs as a different, unknown address.
#[test]
fn a_sorted_map_or_reordered_fields_produce_a_different_hash() {
    let json = r#"{"type":"order","orders":[{"a":1,"b":true,"p":"1800","s":"0.02","r":false,
                   "t":{"limit":{"tif":"Gtc"}}}],"grouping":"na"}"#;
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(hash(&value, ORDER_NONCE), "356ed851ee8e45e84693e18cb0a1a0a8b5d9322b7cc41ee3fe69c5475258e433");

    #[derive(Serialize)]
    struct Reordered {
        orders: Vec<OrderWire>,
        #[serde(rename = "type")]
        typ: &'static str,
        grouping: &'static str,
    }
    let reordered = Reordered {
        orders: vec![reference_order()],
        typ: "order",
        grouping: grouping::NA,
    };
    assert_ne!(hash(&reordered, ORDER_NONCE), ORDER_HASH);
}

/// The venue hashes the string form of a number, so "1900.50" is not "1900.5".
#[test]
fn a_trailing_zero_in_a_price_changes_the_hash() {
    assert_eq!(scaled_to_string(190_050_000_000), "1900.5");
    let with_price = |p: &str| {
        let order = OrderWire {
            a: 1,
            b: true,
            p: p.to_string(),
            s: "0.02".to_string(),
            r: false,
            t: OrderType::Limit {
                limit: Limit { tif: "Alo" },
            },
            c: None,
        };
        hash(&order_action(vec![order], grouping::NA), ORDER_NONCE)
    };
    assert_eq!(with_price("1900.5"), "5b69d0e8c2b4104d4a4020b371d3bcd7066fc908052d8566bdc57e4bec5548d0");
    assert_ne!(with_price("1900.50"), with_price("1900.5"));
}

/// The one signature the master key makes. The SDK signs it under chain id 0x66eee.
#[test]
fn the_approve_agent_digest_and_signature_match_the_sdk() {
    let agent = parse_address("0x1234567890123456789012345678901234567890").unwrap();
    let digest =
        approve_agent_digest(0x66eee, "Mainnet", &agent, "parsec-test valid_until 1750000000000", NONCE);
    assert_eq!(hex::encode(digest), "f793aafec4aad2293f25d10bd7d6abffc870191c4f1085fd27dcad252dddbf27");
    assert_eq!(
        hex::encode(sign_digest(&test_key(), &digest)),
        "80328cf90dc0ab62bc5d2d587df842d91dc3e6f09d7f4de623626eceb3389ea8\
         1e50e76e11c452d1b8fcd442929e7b77c490621f0a3ac7f540ada8b4b819cd5e1c"
    );
}
