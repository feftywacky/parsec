//! Signing vectors come from the official hyperliquid-python-sdk, or from an independent msgpack +
//! keccak implementation that reproduces it. No key here is a real wallet.
use crate::model::Model;
use crate::num::{self, SCALE};
use crate::ui::layout;
use crate::ui::theme::Appearance;
use crate::venue::keystore::{self, Keystore, SecretKey, WRONG_PASSPHRASE};
use crate::venue::arbitrum::{self, DepositAuth};
use crate::venue::sign::{Session, action_hash, approve_agent_digest, parse_address, parse_key, sign_digest, sign_l1, withdraw_digest};
use crate::venue::wire::{self, AssetInfo, Cancel, CancelAction, LeverageAction, Level, Order, OrderAction, OrderWire, Status};
use crate::venue::ws::Feed;
use crate::venue::{Event, Progress, Venue};
use k256::ecdsa::SigningKey;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;

const ORDER_HASH: &str = "b8ed9e5a4ea7b2aebdb09fd794221c2599487f6dc8d3bf8f38656ab295f36120";
const ORDER_NONCE: u64 = 1690393044548;
const NONCE: u64 = 1716531066415;

fn test_key() -> SigningKey {
    SigningKey::from_slice(&hex::decode("e908f86dbb4d55ac876378565aafeabc187f6690f046459397b17d9b9a19688e").unwrap()).unwrap()
}

fn orders(orders: Vec<OrderWire>, grouping: &'static str) -> OrderAction {
    OrderAction { typ: "order", orders, grouping }
}

fn hash<T: Serialize>(action: &T, nonce: u64) -> String {
    hex::encode(action_hash(action, nonce))
}

fn reference_order() -> OrderWire {
    OrderWire::limit(1, true, 1_800 * SCALE, 2_000_000, false, "Gtc")
}

#[test]
fn order_hash_and_signatures_match_the_sdk() {
    let connection_id = action_hash(&orders(vec![reference_order()], "na"), ORDER_NONCE);
    assert_eq!(hex::encode(connection_id), ORDER_HASH);
    assert_eq!(
        hex::encode(sign_l1(&test_key(), &connection_id, true)),
        "380b70e9e76181609c7d9f2ece74cf7717a0254f9d751137ffaedff685e81cc727c1e43069db58d728e996b91112aff57a24f3d9221635adc053f20aa4283ad81b"
    );

    let connection_id: [u8; 32] = hex::decode("de6c4037798a4434ca03cd05f00e3b803126221375cd1e7eaaaf041768be06eb").unwrap().try_into().unwrap();
    assert_eq!(
        hex::encode(sign_l1(&test_key(), &connection_id, true)),
        "fa8a41f6a3fa728206df80801a83bcbfbab08649cd34d9c0bfba7c7b2f99340f53a00226604567b98a1492803190d65a201d6805e5831b7044f17fd530aec7841c"
    );
    assert_eq!(
        hex::encode(sign_l1(&test_key(), &connection_id, false)),
        "1713c0fc661b792a50e8ffdd59b637b1ed172d9a3aa4d801d9d88646710fb74b33959f4d075a7ccbec9f2374a6da21ffa4448d58d0413a0d335775f680a881431c"
    );
}

#[test]
fn cancel_leverage_trigger_bracket_and_post_only_hashes_match() {
    let cancel = CancelAction { typ: "cancel", cancels: vec![Cancel { a: 0, o: 77738308 }] };
    assert_eq!(hash(&cancel, NONCE), "58fefefde91b408ec5b5fb9ac5ea146a8973ff0cfabc11c1716fe0e2b92a4840");
    let leverage = LeverageAction { typ: "updateLeverage", asset: 0, is_cross: true, leverage: 5 };
    assert_eq!(hash(&leverage, NONCE), "855ba6119883575b6c91e286f50c3f77eda06ddb62d3ab6b04a6b982d222d100");

    let take_profit = OrderWire::trigger(1, false, 3_500 * SCALE, 3_500 * SCALE, 2_000_000, true, true);
    assert_eq!(hash(&orders(vec![take_profit], "normalTpsl"), NONCE), "309b5f54681d10f64cde979647f49e0f4147551e3c6be379b1bd28019b88a98f");

    let entry = OrderWire::limit(4, false, 60_000 * SCALE, 1_500_000, false, "Ioc");
    let mut stop = OrderWire::trigger(4, true, 6_125_050_000_000, 61_300 * SCALE, 1_500_000, false, false);
    stop.c = Some(format!("0x{}", "ab".repeat(16)));
    assert_eq!(hash(&orders(vec![entry, stop], "positionTpsl"), NONCE), "6d85812a77de794e3d487d521ec13cd0eff443a3a691f499059acd57d96622d3");

    let post_only = OrderWire::limit(1, true, 190_050_000_000, 2_000_000, false, "Alo");
    assert_eq!(hash(&orders(vec![post_only], "na"), ORDER_NONCE), "5b69d0e8c2b4104d4a4020b371d3bcd7066fc908052d8566bdc57e4bec5548d0");
}

#[test]
fn a_trailing_zero_in_a_price_changes_the_hash() {
    assert_eq!(num::wire(190_050_000_000), "1900.5");
    let with_price = |p: &str| {
        let mut order = OrderWire::limit(1, true, 0, 2_000_000, false, "Alo");
        order.p = p.to_string();
        hash(&orders(vec![order], "na"), ORDER_NONCE)
    };
    assert_eq!(with_price("1900.5"), "5b69d0e8c2b4104d4a4020b371d3bcd7066fc908052d8566bdc57e4bec5548d0");
    assert_ne!(with_price("1900.50"), with_price("1900.5"));
}

#[test]
fn approve_agent_digest_and_signature_match_the_sdk() {
    let agent = parse_address("0x1234567890123456789012345678901234567890").unwrap();
    let digest = approve_agent_digest(0x66eee, "Mainnet", &agent, "parsec-test valid_until 1750000000000", NONCE);
    assert_eq!(hex::encode(digest), "f793aafec4aad2293f25d10bd7d6abffc870191c4f1085fd27dcad252dddbf27");
    assert_eq!(
        hex::encode(sign_digest(&test_key(), &digest)),
        "80328cf90dc0ab62bc5d2d587df842d91dc3e6f09d7f4de623626eceb3389ea81e50e76e11c452d1b8fcd442929e7b77c490621f0a3ac7f540ada8b4b819cd5e1c"
    );
}

#[test]
fn withdrawal_signature_matches_the_sdk() {
    let key = parse_key("0x0123456789012345678901234567890123456789012345678901234567890123").unwrap();
    let digest = withdraw_digest(0x66eee, "Testnet", "0x5e9ee1089755c3435139848e47e6635505d5a13a", "1", 1687816341423);
    assert_eq!(
        hex::encode(sign_digest(&key, &digest)),
        "8363524c799e90ce9bc41022f7c39b4e9bdba786e5f9c72b20e43e1462c37cf958b1411a775938b83e29182e8ef74975f9054c8e97ebf5ec2dc8d51bfc8938811c"
    );
}

#[test]
fn deposits_route_through_circles_forwarder_to_this_account() {
    let chain = &arbitrum::MAINNET;
    let account = [0xab; 20];
    let hook = arbitrum::forward_hook(&account);
    assert_eq!(hex::encode(&hook), format!("{}{}0000000000000018{}00000000", hex::encode("cctp-forward"), "00".repeat(12), "ab".repeat(20)));
    let auth = DepositAuth { amount: 10_000_000, valid_after: 1, valid_before: 2, nonce: [7; 32], signature: [9; 65], max_fee: 200_000, recipient: &account };
    let data = arbitrum::deposit_call(chain, &auth);
    let word = |i: usize| hex::encode(&data[4 + 32 * i..4 + 32 * (i + 1)]);
    let forwarder = format!("{}{}", "00".repeat(12), hex::encode(chain.forwarder));
    assert_eq!((word(0), word(8)), (word(8), format!("{:064x}", 10_000_000)));
    assert_eq!((word(9), word(10), word(11)), (format!("{:064x}", 19), forwarder.clone(), forwarder));
    assert_eq!((word(12), word(13), word(15)), (format!("{:064x}", 200_000), format!("{:064x}", 1000), format!("{:064x}", hook.len())));
    assert_eq!(&data[4 + 32 * 16..4 + 32 * 16 + hook.len()], &hook[..]);
    assert_eq!(data.len(), 4 + 32 * 18);
}

fn scratch_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("parsec-test-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn keystore_round_trips_and_refuses_a_wrong_passphrase_or_tampered_header() {
    let dir = scratch_dir("keystore");
    let path = dir.join("keystore-testnet.json");
    let key = [7u8; 32];
    let master = "0x1234567890123456789012345678901234567890".to_string();
    let sealed = Keystore::seal("testnet", master.clone(), "0xabc".into(), "parsec-x".into(), u64::MAX / 2, 1, &key, "correct horse").unwrap();
    sealed.write(&path).unwrap();
    assert!(sealed.write(&path).is_err(), "never written over an existing keystore");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

    let read = Keystore::read(&path).unwrap();
    assert_eq!(read.open("correct horse").unwrap().as_bytes(), &key);
    assert_eq!(read.open("wrong horse").err(), Some(WRONG_PASSPHRASE));
    let session = keystore::unlock(false, &path, "correct horse", 2).unwrap();
    assert_eq!(session.master_address(), master);
    assert!(session.next_nonce(5) < session.next_nonce(5));
    assert!(keystore::unlock(true, &path, "correct horse", 2).unwrap_err().contains("for testnet"));
    assert!(keystore::unlock(false, &path, "correct horse", u64::MAX).unwrap_err().contains("expired"));

    let mut tampered: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    tampered["master_address"] = json!("0x9999999999999999999999999999999999999999");
    let tampered: Keystore = serde_json::from_value(tampered).unwrap();
    assert_eq!(tampered.open("correct horse").err(), Some(WRONG_PASSPHRASE));

    assert_eq!(keystore::reset(&path).unwrap(), 1);
    assert!(!path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn decimals_parse_and_print_on_the_wire_exactly() {
    for (text, value) in [("1900.50", 190_050_000_000), ("0.00000001", 1), ("-2.5", -250_000_000), ("1.000000005", 100_000_001), ("42", 42 * SCALE), (".5", 50_000_000)] {
        assert_eq!(num::parse(text), Some(value), "{text}");
    }
    for bad in ["", ".", "abc", "1.2.3", "1e5", "--1", "1,000"] {
        assert_eq!(num::parse(bad), None, "{bad:?}");
    }
    for (value, text) in [(190_050_000_000, "1900.5"), (0, "0"), (-1, "-0.00000001"), (2_000_000, "0.02"), (42 * SCALE, "42")] {
        assert_eq!(num::wire(value), text);
        assert_eq!(num::parse(text), Some(value));
    }
}

#[test]
fn rounded_prices_are_always_valid_at_the_venue_and_round_the_right_way() {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..20_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let raw = (x % 2_000_000_000_000_000) as i64 + 1;
        let szd = (x >> 40) as u8 % 6;
        for up in [false, true] {
            let px = num::round_px(raw, szd, up);
            if px == 0 {
                assert!(!up && raw < SCALE, "only a sub-unit price rounding down may vanish");
                continue;
            }
            assert!(num::is_valid_px(px, szd), "{raw} szd {szd} up {up} -> {px}");
            assert!(if up { px >= raw } else { px <= raw }, "{raw} szd {szd} up {up} -> {px}");
        }
        assert!(num::passive_px(raw, true, szd) <= raw && num::passive_px(raw, false, szd) >= raw);
    }
    let reference = 50_000 * SCALE;
    assert_eq!(num::marketable_px(reference, true, 5), 52_500 * SCALE);
    assert_eq!(num::marketable_px(reference, false, 5), 47_500 * SCALE);
}

fn levels(expected: &Value) -> Vec<(i64, i64)> {
    expected.as_array().unwrap().iter().map(|l| (num::scaled(l[0].as_str().unwrap()), num::scaled(l[1].as_str().unwrap()))).collect()
}

fn book_events(rx: &mut tokio::sync::mpsc::UnboundedReceiver<Event>) -> Vec<(u64, Vec<Level>, Vec<Level>)> {
    let mut out = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let Event::Book { time, bids, asks, .. } = event {
            out.push((time, bids, asks));
        }
    }
    out
}

#[test]
fn l2_diffs_rebuild_the_book_the_venue_describes() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ws/l2_btc.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut feed = Feed::new(tx);
    let messages = fixture["messages"].as_array().unwrap();
    for message in messages {
        assert_eq!(feed.on_text(&message.to_string()), None);
    }
    let books = book_events(&mut rx);
    assert_eq!(books.len(), messages.len());
    let (time, bids, asks) = books.last().unwrap();
    let pairs = |side: &[Level]| side.iter().map(|l| (l.px, l.sz)).collect::<Vec<_>>();
    assert_eq!(*time, fixture["expected_time"].as_u64().unwrap());
    assert_eq!(pairs(bids), levels(&fixture["expected_bids"]));
    assert_eq!(pairs(asks), levels(&fixture["expected_asks"]));
}

#[test]
fn a_diff_that_does_not_fit_asks_for_a_fresh_snapshot() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut feed = Feed::new(tx);
    let snapshot = json!({"channel": "l2", "data": {"s": {"coin": "BTC", "time": 10, "levels": [
        [{"px": "100", "sz": "1", "n": 1}, {"px": "99", "sz": "2", "n": 1}],
        [{"px": "101", "sz": "1", "n": 1}]]}}})
    .to_string();
    let diff = |t: u64, l: Value, r: Value| json!({"channel": "l2", "data": {"u": {"c": "BTC", "t": t, "l": l, "r": r}}}).to_string();
    assert_eq!(feed.on_text(&snapshot), None);
    let ok = diff(11, json!([[{"p": "100", "s": "3"}, {"p": "98", "s": "4"}], []]), json!([[1], []]));
    assert_eq!(feed.on_text(&ok), None);
    let (_, bids, _) = book_events(&mut rx).pop().unwrap();
    assert_eq!(bids.iter().map(|l| (l.px / SCALE, l.sz / SCALE)).collect::<Vec<_>>(), [(100, 3), (98, 4)]);

    assert_eq!(feed.on_text(&diff(5, json!([[], []]), json!([[9], []]))), None, "an older diff is ignored");
    assert_eq!(feed.on_text(&diff(12, json!([[], []]), json!([[9], []]))), Some("BTC".into()));
    assert_eq!(feed.on_text(&ok), None, "diffs are dropped until the next snapshot");
    book_events(&mut rx);
    assert_eq!(feed.on_text(&snapshot), None);
    assert_eq!(feed.on_text(&diff(13, json!([[{"p": "102", "s": "1"}], []]), json!([[], []]))), Some("BTC".into()), "a crossed book resyncs");
}

#[test]
fn exchange_replies_map_to_per_order_errors() {
    let refused = json!({"status": "err", "response": "User or API Wallet does not exist."});
    assert_eq!(wire::errors(&refused, 2), vec![Some("User or API Wallet does not exist.".to_string()); 2]);
    let mixed = json!({"status": "ok", "response": {"type": "order", "data": {"statuses": [
        {"resting": {"oid": 1}}, {"error": "Order must have minimum value of $10."}, {"filled": {"oid": 2}}, "waitingForTrigger"]}}});
    assert_eq!(wire::errors(&mixed, 4), vec![None, Some("Order must have minimum value of $10.".to_string()), None, None]);
    let batch = json!({"status": "ok", "response": {"type": "order", "data": {"status": {"error": "Too many open orders"}}}});
    assert_eq!(wire::errors(&batch, 1), vec![Some("Too many open orders".to_string())]);
    assert_eq!(wire::errors(&json!({"status": "ok", "response": {"type": "default"}}), 1), vec![None]);
}

fn order(oid: u64, status: Status) -> Order {
    Order { coin: "BTC".into(), side: "B".into(), limit_px: 50_000 * SCALE, sz: SCALE, orig_sz: SCALE, oid, timestamp: oid, status, ..Default::default() }
}

#[test]
fn a_stale_open_orders_snapshot_keeps_live_changes_from_the_last_two_seconds() {
    let missing = std::env::temp_dir().join(format!("parsec-test-missing-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    let mut trigger = order(2, Status::Open);
    trigger.is_trigger = true;
    trigger.trigger_px = 49_000 * SCALE;
    trigger.order_type = "Stop Market".into();
    m.apply(Event::OpenOrders(vec![trigger]));
    m.apply(Event::OrderUpdates(vec![order(1, Status::Open), order(2, Status::Open)]));
    let open = |m: &Model| m.open_orders.iter().map(|o| o.oid).collect::<Vec<_>>();
    assert_eq!(open(&m), [2, 1]);
    assert!(m.open_orders[0].is_trigger && m.open_orders[0].trigger_px == 49_000 * SCALE, "an update keeps the trigger it lacks");

    m.apply(Event::OrderUpdates(vec![order(2, Status::Canceled)]));
    assert_eq!(open(&m), [1]);
    m.apply(Event::OpenOrders(vec![order(2, Status::Open)]));
    assert_eq!(open(&m), [1], "a snapshot taken before the cancel and the new order landed is corrected");
    assert_eq!(m.history.back().map(|o| (o.oid, o.status)), Some((2, Status::Canceled)));
}

#[test]
fn chart_panes_share_subscriptions_and_keep_what_another_pane_still_needs() {
    let missing = std::env::temp_dir().join(format!("parsec-test-none-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    let asset = |name: &str| AssetInfo { name: name.into(), sz_decimals: 4, max_leverage: 40, is_delisted: false, only_isolated: false, margin_mode: None };
    m.apply(Event::Meta(vec![asset("BTC"), asset("ETH")]));
    let trades = |m: &Model, coin: &str| m.subs.iter().filter(|p| **p == json!({"type": "trades", "coin": coin})).count();
    m.set_charts(&[("BTC".into(), 0), ("ETH".into(), 1)]);
    assert_eq!((trades(&m, "BTC"), trades(&m, "ETH")), (1, 1));
    m.select("ETH");
    assert_eq!((trades(&m, "BTC"), trades(&m, "ETH")), (1, 1), "a pane still charting BTC keeps its trades");
    assert!(m.subs.iter().all(|p| p["type"] == "trades" || p["coin"] != "BTC" && p["c"] != "BTC"), "BTC book feeds dropped");
    m.set_charts(&[("ETH".into(), 0)]);
    assert_eq!((trades(&m, "BTC"), trades(&m, "ETH")), (0, 1), "the trading coin keeps its trades when no pane needs them");
}

#[test]
fn roe_matches_the_venue() {
    let p: wire::Position = serde_json::from_value(json!({
        "coin": "BTC", "szi": "-1.02454", "leverage": {"type": "isolated", "value": 8, "rawUsd": "56204.334062"},
        "entryPx": "48734.2", "positionValue": "46772.30008", "unrealizedPnl": "3157.85752", "returnOnEquity": "0.5059639579",
        "liquidationPx": "54180.8552077692", "marginUsed": "9432.033982", "maxLeverage": 40,
        "cumFunding": {"allTime": "-208.663104", "sinceOpen": "-40.096703", "sinceChange": "-40.096703"}
    }))
    .unwrap();
    assert_eq!(crate::model::roe_bps(p.unrealized_pnl, &p), p.return_on_equity / 10_000);
    assert_eq!(crate::model::roe_bps(p.unrealized_pnl, &p), 5059);
}

#[test]
fn refused_leverage_change_is_counted_once() {
    let missing = std::env::temp_dir().join(format!("parsec-test-missing-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    m.apply(Event::LeverageSet(None));
    assert_eq!(m.margin_refusal.0, 0);
    let reason = "Isolated position does not have sufficient margin available to decrease leverage.";
    m.apply(Event::LeverageSet(Some(reason.into())));
    assert_eq!(m.margin_refusal, (1, reason.to_string()));
}

#[test]
fn market_contexts_start_from_a_snapshot_and_keep_what_a_later_message_leaves_out() {
    use base64::Engine;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut feed = Feed::new(tx);
    let message = |dexes: Value| {
        let packed = miniz_oxide::deflate::compress_to_vec(dexes.to_string().as_bytes(), 6);
        json!({"channel": "pac", "data": base64::engine::general_purpose::STANDARD.encode(packed)}).to_string()
    };
    let mut contexts = || match rx.try_recv() {
        Ok(Event::Contexts(rows)) => rows.iter().map(|c| (c.mark_px / SCALE, c.prev_day_px / SCALE, c.day_ntl_vlm / SCALE)).collect::<Vec<_>>(),
        _ => panic!("expected market contexts"),
    };
    let full = |mark: &str| json!({"markPx": mark, "prevDayPx": "90", "dayNtlVlm": "5000", "oraclePx": mark, "openInterest": "1", "funding": "0.0"});
    feed.on_text(&message(json!([["other", [full("7")]], ["", [full("100"), full("20")]]])));
    assert_eq!(contexts(), [(100, 90, 5000), (20, 90, 5000)]);
    feed.on_text(&message(json!([["", [{}, {"markPx": "21"}]]])));
    assert_eq!(contexts(), [(100, 90, 5000), (21, 90, 5000)]);
}

#[test]
fn disconnecting_clears_the_account_and_ignores_what_still_arrives_for_it() {
    let missing = std::env::temp_dir().join(format!("parsec-test-disconnect-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    let state = || -> wire::Clearinghouse {
        let summary = json!({"accountValue": "10", "totalMarginUsed": "0", "totalNtlPos": "0", "totalRawUsd": "10"});
        serde_json::from_value(json!({"marginSummary": summary, "crossMarginSummary": summary, "crossMaintenanceMarginUsed": "0", "withdrawable": "10", "assetPositions": [], "time": 5})).unwrap()
    };
    m.session = Some(std::sync::Arc::new(Session::new(false, [1; 20], SecretKey::new([1; 32]))));
    m.account = Some(state());
    m.apply(Event::OpenOrders(vec![order(1, Status::Open)]));
    m.apply(Event::Spot { total: SCALE, hold: 0 });

    m.transfer = Some(Progress::Working("sending".into()));
    m.disconnect();
    assert!(m.session.is_some(), "a transfer in progress keeps the account connected");

    m.transfer = None;
    m.disconnect();
    let signed_out = |m: &Model| m.session.is_none() && m.account.is_none() && m.open_orders.is_empty() && m.spot.is_none();
    assert!(signed_out(&m));
    m.apply(Event::Account(state()));
    m.apply(Event::OpenOrders(vec![order(1, Status::Open)]));
    m.apply(Event::Spot { total: SCALE, hold: 0 });
    assert!(signed_out(&m));
}

#[test]
fn settings_from_older_versions_still_load() {
    let prefs = |text: &str| serde_json::from_str::<layout::Prefs>(text).unwrap().appearance;
    assert!(prefs(r#"{"appearance": "system"}"#).is_none() && prefs("{}").is_none());
    assert!(prefs(r#"{"appearance": "dark"}"#) == Some(Appearance::Dark) && prefs(r#"{"appearance": "light"}"#) == Some(Appearance::Light));

    let old: layout::Saved = serde_json::from_str(r#"{"panes": [{"coin": "ETH", "interval": "1d"}], "active": 0}"#).unwrap();
    assert!(old.favorites.is_empty() && !old.ticker_top && old.panes.len() == 1);
    let saved = layout::Saved { favorites: vec!["SOL".into(), "BTC".into()], ticker_top: true, ..old };
    assert!(serde_json::from_str::<layout::Saved>(&serde_json::to_string(&saved).unwrap()).unwrap() == saved);
    assert_eq!(layout::interval_index("1w"), Some(11));
}

#[test]
fn withdrawable_follows_the_balance_the_account_mode_draws_on() {
    let missing = std::env::temp_dir().join(format!("parsec-test-withdrawable-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    let summary = json!({"accountValue": "14", "totalMarginUsed": "14", "totalNtlPos": "0", "totalRawUsd": "14"});
    let state = json!({"marginSummary": summary, "crossMarginSummary": summary, "crossMaintenanceMarginUsed": "0", "withdrawable": "3", "assetPositions": [], "time": 5});
    m.apply(Event::Account(serde_json::from_value(state).unwrap()));
    m.apply(Event::Spot { total: 288 * SCALE, hold: 14 * SCALE });
    assert_eq!(m.withdrawable(), None, "unknown until the venue reports the account mode");
    m.apply(Event::Pooled(false));
    assert_eq!(m.withdrawable(), Some(3 * SCALE));
    m.apply(Event::Pooled(true));
    assert_eq!(m.withdrawable(), Some(274 * SCALE));
    m.apply(Event::Spot { total: 48 * SCALE, hold: -500 * SCALE });
    assert_eq!(m.withdrawable(), Some(48 * SCALE), "borrowing room is not a balance");
    m.apply(Event::Spot { total: 5 * SCALE, hold: 9 * SCALE });
    assert_eq!(m.withdrawable(), Some(0));
}

#[test]
fn transfer_results_are_recorded_even_when_nobody_is_looking() {
    let missing = std::env::temp_dir().join(format!("parsec-test-transfer-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    m.apply(Event::Transfer(Progress::Working("sending".into())));
    assert!(m.transferring() && m.notices.is_empty());
    m.apply(Event::Transfer(Progress::Failed("refused".into())));
    m.apply(Event::Transfer(Progress::Done("confirmed".into())));
    assert!(!m.transferring());
    assert_eq!(m.notices.iter().map(|n| (n.level, n.text.as_str())).collect::<Vec<_>>(), [(2, "refused"), (0, "confirmed")]);
}

type Sent = std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>;

fn fake_arbitrum(send: fn() -> Option<Value>) -> (arbitrum::Chain, Sent) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url: &'static str = format!("http://{}", listener.local_addr().unwrap()).leak();
    let seen = Sent::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let (mut first, mut length) = (String::new(), 0);
            reader.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let answer = if first.starts_with("GET") {
                Some(json!([{"finalityThreshold": 1000, "minimumFee": 0, "forwardFee": {"high": 200000}}]))
            } else {
                let call: Value = serde_json::from_slice(&body).unwrap();
                let method = call["method"].as_str().unwrap().to_string();
                log.lock().unwrap().push((method.clone(), call["params"].clone()));
                let result = |value: Value| Some(json!({"jsonrpc": "2.0", "id": 1, "result": value}));
                match method.as_str() {
                    "eth_chainId" => result(json!("0xa4b1")),
                    "eth_call" => result(json!("0x4c4b40")),
                    "eth_getBalance" => result(json!("0x38d7ea4c68000")),
                    "eth_estimateGas" => result(json!("0x2cb9d")),
                    "eth_gasPrice" => result(json!("0x1312d00")),
                    "eth_getTransactionCount" => result(json!("0x3")),
                    "eth_sendRawTransaction" => send(),
                    _ => result(json!({"status": "0x1"})),
                }
            };
            if let Some(answer) = answer.map(|a| a.to_string()) {
                let _ = write!(reader.get_mut(), "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
            }
        }
    });
    (arbitrum::Chain { rpc: url, fees: url, ..arbitrum::MAINNET }, seen)
}

fn try_deposit(chain: &arbitrum::Chain, amount: u64) -> Result<String, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    runtime.block_on(arbitrum::deposit(&reqwest::Client::new(), chain, test_key(), [0xab; 20], amount, |_| {}))
}

#[test]
fn a_deposit_whose_send_got_no_answer_is_followed_to_its_receipt() {
    let (chain, seen) = fake_arbitrum(|| None);
    let hash = try_deposit(&chain, 5_000_000).unwrap();
    let seen = seen.lock().unwrap();
    let raw = seen.iter().find(|(method, _)| method == "eth_sendRawTransaction").unwrap().1[0].as_str().unwrap().to_string();
    assert_eq!(hash, format!("0x{}", hex::encode(crate::venue::sign::keccak(&hex::decode(&raw[2..]).unwrap()))));
    assert_eq!(seen.last().unwrap(), &("eth_getTransactionReceipt".to_string(), json!([hash])));
}

#[test]
fn a_refused_deposit_says_nothing_was_sent() {
    let (chain, seen) = fake_arbitrum(|| Some(json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "nonce too low"}})));
    assert_eq!(try_deposit(&chain, 5_000_000).unwrap_err(), "Arbitrum refused the deposit, so nothing was sent: nonce too low");
    assert_eq!(try_deposit(&chain, 5_000_001).unwrap_err(), "Your Arbitrum wallet holds 5 USDC.");
    assert_eq!(try_deposit(&chain, 200_000).unwrap_err(), "Circle quotes a 0.2 USDC fee for this deposit, so nothing was sent.");
    assert_eq!(seen.lock().unwrap().iter().filter(|(method, _)| method == "eth_sendRawTransaction").count(), 1);
}

fn asset_data(leverage: u32, max: [&str; 2], available: [&str; 2], mark: &str) -> wire::AssetData {
    serde_json::from_value(json!({
        "user": "0x0", "coin": "BTC", "leverage": {"type": "cross", "value": leverage},
        "maxTradeSzs": max, "availableToTrade": available, "markPx": mark
    }))
    .unwrap()
}

fn account_model(name: &str, pooled: bool, value: &str, used: &str, withdrawable: &str, spot: [&str; 2]) -> Model {
    let missing = std::env::temp_dir().join(format!("parsec-test-{name}-{}", std::process::id())).join("keystore-testnet.json");
    let mut m = Model::new(Venue::offline(false), missing);
    let summary = json!({"accountValue": value, "totalMarginUsed": used, "totalNtlPos": "0", "totalRawUsd": value});
    m.coin = "BTC".into();
    m.account = Some(
        serde_json::from_value(json!({
            "marginSummary": summary, "crossMarginSummary": summary, "crossMaintenanceMarginUsed": "0",
            "withdrawable": withdrawable, "assetPositions": [], "time": 5
        }))
        .unwrap(),
    );
    m.spot = Some((num::input(spot[0]).unwrap(), num::input(spot[1]).unwrap()));
    m.pooled = Some(pooled);
    m
}

#[test]
fn a_full_size_order_fits_what_the_venue_makes_available_on_every_account_type() {
    let cases = [
        ("disabled", false, ["31410.916727", "180.444", "31230.472727"], ["0", "0"], asset_data(10, ["7.00302", "6.92302"], ["31591.323522", "31230.435522"], "45111.0")),
        ("default", false, ["42989.504524", "3402.627084", "38412.037312"], ["26338.159727", "2561.404767"], asset_data(40, ["35.11949", "35.09965"], ["39603.370885", "39580.997813"], "45107.0")),
        ("unified", true, ["193.873932", "48.51688", "0"], ["241.564145", "194.067522"], asset_data(40, ["0.17117", "0.25721"], ["193.041246", "290.075007"], "45111.0")),
        ("unified-idle", true, ["903.57539", "399.905195", "0"], ["903.57539", "903.57539"], asset_data(25, ["0.27915", "0.50081"], ["503.664762", "903.601466"], "45107.0")),
        ("portfolio", true, ["13051.132408", "13044.870397", "6.262011"], ["18774.6921", "13039.013952"], asset_data(10, ["4.17891", "1.27157"], ["18849.809337", "5735.670799"], "45107.0")),
    ];
    let taker = 45_000;
    for (name, pooled, [value, used, withdrawable], spot, data) in cases {
        let mut m = account_model(name, pooled, value, used, withdrawable, spot);
        m.apply(Event::AssetData { coin: "BTC".into(), data: data.clone() });
        assert_eq!(m.free_collateral(), data.available_to_trade[0].min(data.available_to_trade[1]), "{name}");
        let lev = data.leverage.value;
        for is_buy in [true, false] {
            let largest = data.largest_order(is_buy, lev, None);
            assert_eq!(largest, data.max_trade_szs[!is_buy as usize], "{name}");
            let full = num::round_sz(crate::model::leaving_room_for_fee(largest, lev, taker), 5);
            let cost = |sz: i64| {
                let value = num::notional(data.mark_px, sz);
                crate::model::initial_margin(value, lev) + crate::model::fee_estimate(value, taker)
            };
            assert!(full > 0 && full <= largest, "{name}: a full size order is never blocked");
            assert!(cost(full) <= data.available(is_buy), "{name}: margin and fee fit");
            assert!(cost(full + 2 * SCALE / 100_000) > data.available(is_buy), "{name}: nothing is left unused");
        }
    }
}

#[test]
fn the_largest_order_follows_the_venue_cap_the_leverage_and_a_resting_price() {
    let capped = asset_data(40, ["3305.09119", "3325.57366"], ["5895273.217252", "5918369.773502"], "45105.0");
    assert_eq!(capped.largest_order(true, 40, None), num::input("3305.09119").unwrap());

    let data = asset_data(10, ["2", "2"], ["10000", "10000"], "50000");
    assert_eq!(data.largest_order(true, 20, None), 4 * SCALE);
    assert_eq!(data.largest_order(true, 5, None), SCALE);
    assert_eq!(data.largest_order(false, 10, Some(100_000 * SCALE)), SCALE);
    assert_eq!(data.largest_order(true, 10, Some(25_000 * SCALE)), 2 * SCALE);
    assert_eq!(data.largest_order(true, 10, Some(0)), 2 * SCALE);

    let broke = asset_data(10, ["0", "0"], ["-3.5", "0"], "50000");
    assert_eq!((broke.available(true), broke.largest_order(true, 20, None)), (0, 0));
}

#[test]
fn spot_usdc_backs_perps_only_on_accounts_with_one_shared_balance() {
    for (pooled, cash) in [(false, 10), (true, 100)] {
        let mut m = account_model(if pooled { "shared" } else { "separate" }, pooled, "10", "0", "10", ["100", "0"]);
        assert_eq!(m.free_collateral(), cash * SCALE);
        assert_eq!(m.cash_collateral(), cash * SCALE);
        m.apply(Event::AssetData { coin: "ETH".into(), data: asset_data(10, ["1", "1"], ["7", "7"], "50000") });
        assert_eq!(m.free_collateral(), cash * SCALE, "another coin's figures are not used");
    }
}

fn held(kind: &str, leverage: u32, size: &str, entry: &str, value: &str, margin: &str, pnl: &str) -> wire::Position {
    serde_json::from_value(json!({
        "coin": "TAO", "cumFunding": {"sinceOpen": "0"}, "entryPx": entry, "leverage": {"type": kind, "value": leverage},
        "marginUsed": margin, "positionValue": value, "returnOnEquity": "0", "szi": size, "unrealizedPnl": pnl
    }))
    .unwrap()
}

#[test]
fn an_order_that_adds_to_a_position_pays_its_own_margin_in_full() {
    use crate::model::order_margin;
    let usd = |v: i64| v * SCALE;
    let winning = held("isolated", 5, "10", "100", "1200", "400", "200");
    let losing = held("isolated", 5, "10", "100", "900", "100", "-100");
    let short = held("isolated", 5, "-10", "100", "800", "400", "200");
    let cross = held("cross", 5, "10", "100", "1200", "240", "200");
    assert_eq!(order_margin(None, usd(10), usd(120), 5, false), usd(240));
    assert_eq!(order_margin(Some(&winning), usd(10), usd(120), 5, false), usd(240));
    assert_eq!(order_margin(Some(&losing), usd(10), usd(90), 5, false), usd(180));
    assert_eq!(order_margin(Some(&short), usd(-10), usd(80), 5, false), usd(160));
    assert_eq!(order_margin(Some(&cross), usd(10), usd(120), 5, true), usd(240));
    assert_eq!(order_margin(Some(&losing), usd(-4), usd(90), 5, false), 0, "a smaller position needs nothing new");
    assert_eq!(order_margin(Some(&winning), usd(-10), usd(120), 5, false), 0);
    assert_eq!(order_margin(Some(&winning), usd(-40), usd(120), 5, false), usd(320), "a flip is paid from the margin it frees");
}

#[test]
fn estimated_liquidation_leaves_exactly_the_maintenance_margin() {
    use crate::model::{blended_entry, cross_liquidation, isolated_liquidation, maintenance_margin, order_margin};
    let usd = |v: i64| v * SCALE;
    let rate = SCALE / 10;
    let close = |a: i64, b: i64| assert!((a - b).abs() < 100, "{a} is not {b}");
    for (size, mark, margin, pnl) in [(10, 120, "400", 200), (10, 90, "100", -100), (-10, 80, "400", 200), (-10, 110, "100", -100)] {
        let p = held("isolated", 5, &size.to_string(), "100", &(10 * mark).to_string(), margin, &pnl.to_string());
        for order in [0, size] {
            let entry = blended_entry(p.entry_px, p.szi, usd(mark), usd(order));
            let resulting = p.szi + usd(order);
            let added = if order == 0 { 0 } else { order_margin(Some(&p), usd(order), usd(mark), 5, false) };
            let liq = isolated_liquidation(Some(&p), added, entry, resulting, 5, rate);
            let equity_there = p.margin_used + added + num::mul_div(resulting, liq - usd(mark), SCALE);
            close(equity_there, maintenance_margin(num::notional(liq, resulting.abs()), rate));

            let p = held("cross", 5, &size.to_string(), "100", &(10 * mark).to_string(), margin, &pnl.to_string());
            let (account, others) = (usd(700), usd(30));
            let liq = cross_liquidation(Some(&p), account, others + maintenance_margin(p.position_value, rate), entry, resulting, rate);
            let equity_there = account + num::mul_div(resulting, liq - usd(mark), SCALE);
            close(equity_there, others + maintenance_margin(num::notional(liq, resulting.abs()), rate));
        }
    }
}

#[test]
fn idle_usdc_backs_cross_positions_only_on_accounts_with_one_shared_balance() {
    for (pooled, equity) in [(false, 10), (true, 100)] {
        let m = account_model(if pooled { "equity-shared" } else { "equity-separate" }, pooled, "10", "0", "10", ["100", "0"]);
        assert_eq!(m.cross_equity(m.account.as_ref().unwrap()), equity * SCALE);
    }
}
