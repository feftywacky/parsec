//! The user WebSocket: order updates, fills, funding and account state for the unlocked
//! account, on its own connection so account events never queue behind market data.
//!
//! `orderUpdates` sends no snapshot on subscribe. Resting orders therefore come from the
//! engine's periodic `frontendOpenOrders` pull, and this socket only pulls the account state
//! once per connect so buying power is on screen without waiting for the first push.
use crate::codec::{info, number, string};
use crate::ffi::fetch::{self, Ctx};
use crate::ffi::types::*;
use crate::transport::backoff::Backoff;
use crate::transport::ws::{endpoint, send, Heartbeat, Socket};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// Started once a keystore unlocks (there is no account to subscribe to before then) and
/// runs for the life of the engine.
pub async fn run(ctx: Ctx, master: String, mainnet: bool) {
    let mut backoff = Backoff::default();
    let mut reconnects: u32 = 0;
    loop {
        match tokio_tungstenite::connect_async(endpoint(mainnet)).await {
            Ok((mut socket, _)) => {
                reconnects = 0;
                backoff.reset();
                ctx.events.push(PcEvent::conn(PC_SOCK_USER, PC_CONN_CONNECTED, 0, 0));
                for kind in ["orderUpdates", "userFills", "userFundings", "clearinghouseState", "notification"] {
                    send(&mut socket, "subscribe", &json!({"type": kind, "user": master})).await;
                }
                // Off the socket task, so a slow REST call cannot starve the read loop.
                tokio::spawn(fetch::dispatch(PC_FETCH_CLEARINGHOUSE_STATE, None, 0, 0, ctx.clone(), Some(master.clone())));
                serve(&mut socket, &ctx).await;
            }
            Err(error) => ctx
                .events
                .push(PcEvent::error(-3, &format!("user websocket connect failed: {error}"), 0)),
        }
        ctx.events.push(PcEvent::conn(PC_SOCK_USER, PC_CONN_DISCONNECTED, reconnects, 0));
        reconnects = reconnects.saturating_add(1);
        ctx.events.push(PcEvent::conn(PC_SOCK_USER, PC_CONN_RECONNECTING, reconnects, 0));
        tokio::time::sleep(Duration::from_millis(backoff.next_ms())).await;
    }
}

async fn serve(socket: &mut Socket, ctx: &Ctx) {
    let mut heartbeat = Heartbeat::new(3);
    let mut ping = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if !heartbeat.ping(socket).await {
                    return;
                }
            }
            frame = socket.next() => match frame {
                Some(Ok(Message::Text(text))) => {
                    heartbeat.on_message();
                    match serde_json::from_str::<Value>(&text) {
                        Ok(message) => on_message(ctx, &message),
                        Err(_) if text.starts_with("Websocket connection") => {}
                        Err(_) => ctx.events.push(PcEvent::error(-4, "non-JSON frame from user socket", 0)),
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = socket.send(Message::Pong(payload)).await;
                }
                Some(Ok(Message::Pong(_))) => {
                    if let Some(rtt_us) = heartbeat.on_pong() {
                        ctx.events.push(PcEvent::conn(PC_SOCK_USER, PC_CONN_CONNECTED, 0, rtt_us));
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                _ => {}
            }
        }
    }
}

fn on_message(ctx: &Ctx, message: &Value) {
    let data = message.get("data").unwrap_or(&Value::Null);
    // Subscribing (and every reconnect) replays recent history flagged `isSnapshot`.
    let snapshot = data.get("isSnapshot").and_then(Value::as_bool).unwrap_or(false);
    let rows = |key: &str| data.get(key).and_then(Value::as_array).into_iter().flatten();
    match string(message, "channel").unwrap_or("") {
        "orderUpdates" => {
            for update in data.as_array().into_iter().flatten() {
                let Some(order) = update.get("order") else { continue };
                let Some(asset) = ctx.perp(string(order, "coin").unwrap_or("")) else { continue };
                // This payload has no trigger price, leg or reduce-only flag; the periodic
                // `frontendOpenOrders` snapshot supplies those for resting orders.
                let order_update = PcOrderUpdate {
                    oid: order.get("oid").and_then(Value::as_u64).unwrap_or(0),
                    status: info::order_status_code(string(update, "status").unwrap_or("")),
                    px: number(order, "limitPx"),
                    sz: number(order, "sz"),
                    orig_sz: number(order, "origSz"),
                    trigger_px: 0,
                    is_buy: (string(order, "side") == Some("B")) as u8,
                    reduce_only: 0,
                    is_trigger: 0,
                    tpsl: PC_TPSL_NONE,
                    is_market_trigger: 0,
                };
                let time = order.get("timestamp").and_then(Value::as_u64).unwrap_or(0);
                ctx.events.push(PcEvent::new(PC_EV_ORDER_UPDATE, asset, time, 0, PcEventUnion { order_update }));
            }
        }
        "userFills" => {
            let fills = rows("fills").filter_map(|row| serde_json::from_value(row.clone()).ok()).collect();
            fetch::push_fills(ctx, fills, 0, if snapshot { PC_F_SNAPSHOT } else { 0 });
        }
        "userFundings" => {
            let flags = if snapshot { PC_F_SNAPSHOT } else { 0 };
            for entry in rows("fundings").filter_map(|row| serde_json::from_value(row.clone()).ok()) {
                if let Some(event) = fetch::funding_event(ctx, &entry, 0, flags) {
                    ctx.events.push(event);
                }
            }
        }
        // The socket wraps the state as {"user", "dex", "clearinghouseState": {...}}.
        "clearinghouseState" => {
            let state = data.get("clearinghouseState").unwrap_or(data);
            match serde_json::from_value::<info::ClearinghouseState>(state.clone()) {
                Ok(state) => fetch::push_clearinghouse_state(ctx, &state, 0),
                Err(error) => ctx
                    .events
                    .push(PcEvent::error(-12, &format!("clearinghouseState decode failed: {error}"), 0)),
            }
        }
        "error" => ctx
            .events
            .push(PcEvent::error(-13, data.as_str().unwrap_or("unknown user-socket error"), 0)),
        "notification" => {
            if let Some(text) = string(data, "notification") {
                ctx.events.push(PcEvent::error(0, text, 0));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_state_is_unwrapped_and_fill_snapshots_arrive_oldest_first() {
        let ctx = Ctx::for_tests(&["BTC"]);
        on_message(&ctx, &json!({"channel": "clearinghouseState", "data": {
            "user": "0x01", "dex": "", "clearinghouseState": {
                "assetPositions": [], "crossMaintenanceMarginUsed": "0.0",
                "crossMarginSummary": {"accountValue": "100.0", "totalMarginUsed": "0.0", "totalNtlPos": "0.0"},
                "marginSummary": {"accountValue": "100.0", "totalMarginUsed": "0.0", "totalNtlPos": "0.0"},
                "time": 1, "withdrawable": "100.0"}}}));
        let account = ctx.events.pop().unwrap();
        assert_eq!(account.kind, PC_EV_ACCOUNT);
        assert_eq!(account.flags, PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN | PC_F_SNAPSHOT_END);

        let fill = |coin: &str, time: u64, tid: u64| json!({"closedPnl": "0", "coin": coin, "crossed": true,
            "dir": "Open Long", "oid": 1, "px": "10", "side": "B", "sz": "1", "time": time, "fee": "0.01", "tid": tid});
        on_message(&ctx, &json!({"channel": "userFills", "data": {"isSnapshot": true, "user": "0x01",
            "fills": [fill("BTC", 30, 3), fill("@107", 25, 9), fill("BTC", 10, 1), fill("BTC", 20, 2)]}}));
        let fills: Vec<PcEvent> = std::iter::from_fn(|| ctx.events.pop()).collect();
        // Spot fills are not this client's business; the rest replay in time order.
        assert_eq!(fills.iter().map(|e| unsafe { e.u.fill.tid }).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(fills.iter().all(|e| e.kind == PC_EV_FILL && e.flags == PC_F_SNAPSHOT));
    }
}
