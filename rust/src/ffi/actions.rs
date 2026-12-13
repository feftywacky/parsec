//! Signed `/exchange` actions behind `pc_place_order`, `pc_cancel_*` and `pc_set_leverage`.
//! Each runs as its own task and reports back through events: a `PC_EV_ORDER_ACK` per order
//! or cancel, `PC_EV_ERROR` for everything else.
use crate::codec::exchange::{
    grouping, limit_order, trigger_order, Cancel, CancelAction, LeverageAction, OrderAction,
    OrderWire,
};
use crate::codec::{integer, number, string};
use crate::ffi::fetch::Ctx;
use crate::ffi::types::*;
use crate::session::Session;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// What the venue said about one order or cancel.
#[derive(Default)]
struct Ack {
    status: u16,
    oid: u64,
    filled_sz: i64,
    avg_px: i64,
    err: String,
}

impl Ack {
    fn of(status: u16) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    fn error(message: &str) -> Self {
        Self {
            err: message.to_string(),
            ..Self::of(PC_ACK_ERR)
        }
    }

    fn event(self, req_id: u64, asset: u32) -> PcEvent {
        let ack = PcOrderAck {
            status: self.status,
            oid: self.oid,
            filled_sz: self.filled_sz,
            avg_px: self.avg_px,
            err: c_text(&self.err),
        };
        PcEvent::new(PC_EV_ORDER_ACK, asset, 0, req_id, PcEventUnion { ack })
    }
}

/// One element of an order reply's `statuses`.
fn order_ack(status: &Value) -> Ack {
    if let Some(resting) = status.get("resting") {
        return Ack {
            oid: integer(resting, "oid").unwrap_or(0),
            ..Ack::of(PC_ACK_RESTING)
        };
    }
    if let Some(filled) = status.get("filled") {
        return Ack {
            oid: integer(filled, "oid").unwrap_or(0),
            filled_sz: number(filled, "totalSz"),
            avg_px: number(filled, "avgPx"),
            ..Ack::of(PC_ACK_FILLED)
        };
    }
    match status.as_str() {
        // The children of a TP/SL bracket: parked until the parent fills or triggers.
        Some("waitingForFill") => Ack::of(PC_ACK_WAITING_FOR_FILL),
        Some("waitingForTrigger") => Ack::of(PC_ACK_WAITING_FOR_TRIGGER),
        _ => Ack::error(string(status, "error").unwrap_or("unrecognized order status")),
    }
}

fn cancel_ack(status: &Value) -> Ack {
    match status.as_str() {
        Some("success") => Ack::of(PC_ACK_SUCCESS),
        _ => Ack::error(string(status, "error").unwrap_or("unrecognized cancel status")),
    }
}

/// The reason the venue refused a whole request: `{"status":"err","response":"<reason>"}`.
fn refusal(response: &Value) -> Option<&str> {
    (string(response, "status") == Some("err"))
        .then(|| string(response, "response").unwrap_or("request rejected"))
}

/// Maps a batch reply onto one ack per request. The venue answers in three shapes: a
/// top-level refusal, a `statuses` array with one entry per request, or a single
/// `data.status.error` that applies to the whole batch. Whole-batch errors are replicated so
/// every request still gets its ack.
fn batch_acks(response: &Value, expected: usize, parse: fn(&Value) -> Ack) -> Vec<Ack> {
    let data = response.pointer("/response/data").unwrap_or(&Value::Null);
    let whole_batch = refusal(response).or_else(|| data.pointer("/status/error")?.as_str());
    match (whole_batch, data.get("statuses").and_then(Value::as_array)) {
        (Some(reason), _) => (0..expected).map(|_| Ack::error(reason)).collect(),
        (None, Some(statuses)) => statuses.iter().map(parse).collect(),
        (None, None) => (0..expected).map(|_| Ack::of(PC_ACK_SUCCESS)).collect(),
    }
}

/// Signs `action`, posts it and returns the venue's reply. Only a 429 is retried: it means
/// the request never reached matching, so resending the same nonce cannot double-submit.
/// The address budget is the venue's to enforce -- nothing is rationed locally, because a
/// stale local estimate must never be what stops a cancel from going out.
async fn send<A: Serialize>(session: &Session, ctx: &Ctx, req_id: u64, action: A) -> Result<Value, String> {
    let body = serde_json::to_value(session.sign_action(action, now_ms()))
        .map_err(|e| format!("could not encode the action: {e}"))?;
    ctx.http
        .post_with_retry("/exchange", &body, |wait_ms| {
            ctx.events.push(PcEvent::rate(-1, wait_ms, req_id))
        })
        .await
        .map_err(|e| e.to_string())
}

fn order_wire(o: &PcOrder) -> OrderWire {
    let (is_buy, reduce_only) = (o.is_buy != 0, o.reduce_only != 0);
    if o.tpsl == PC_TPSL_NONE {
        return limit_order(o.asset, is_buy, o.limit_px, o.sz, reduce_only, o.tif, o.cloid);
    }
    let leg = if o.tpsl == PC_TPSL_TP { "tp" } else { "sl" };
    let is_market = o.is_market_trigger != 0;
    trigger_order(o.asset, is_buy, o.limit_px, o.trigger_px, o.sz, reduce_only, is_market, leg, o.cloid)
}

pub async fn place_order(session: Arc<Session>, ctx: Ctx, req_id: u64, req: PcOrderReq) {
    let orders = &req.orders[..(req.n_orders as usize).min(req.orders.len())];
    if orders.is_empty() {
        return ctx.events.push(PcEvent::error(-5, "order batch is empty", req_id));
    }
    let action = OrderAction {
        typ: "order",
        orders: orders.iter().map(order_wire).collect(),
        grouping: match req.grouping {
            PC_GROUP_NORMAL_TPSL => grouping::NORMAL_TPSL,
            PC_GROUP_POSITION_TPSL => grouping::POSITION_TPSL,
            _ => grouping::NA,
        },
    };
    match send(&session, &ctx, req_id, action).await {
        Ok(response) => {
            let acks = batch_acks(&response, orders.len(), order_ack);
            for (ack, order) in acks.into_iter().zip(orders) {
                ctx.events.push(ack.event(req_id, order.asset));
            }
        }
        // Not an ack: after a transport failure the order may or may not be live.
        Err(message) => ctx.events.push(PcEvent::error(-6, &message, req_id)),
    }
}

async fn cancel(session: &Session, ctx: &Ctx, req_id: u64, cancels: Vec<Cancel>) {
    let targets: Vec<(u32, u64)> = cancels.iter().map(|c| (c.a, c.o)).collect();
    let action = CancelAction {
        typ: "cancel",
        cancels,
    };
    match send(session, ctx, req_id, action).await {
        Ok(response) => {
            let acks = batch_acks(&response, targets.len(), cancel_ack);
            for (mut ack, (asset, oid)) in acks.into_iter().zip(targets) {
                // A cancel reply does not echo the oid; carry it so the row can be matched.
                if ack.status == PC_ACK_SUCCESS {
                    ack.oid = oid;
                }
                ctx.events.push(ack.event(req_id, asset));
            }
        }
        Err(message) => ctx.events.push(PcEvent::error(-6, &message, req_id)),
    }
}

pub async fn cancel_order(session: Arc<Session>, ctx: Ctx, req_id: u64, asset: u32, oid: u64) {
    cancel(&session, &ctx, req_id, vec![Cancel { a: asset, o: oid }]).await
}

/// The perp orders in an `openOrders` reply as cancels, plus how many rows were left out
/// because they rest on a market this client does not trade. Those have no perp asset id,
/// and one bad id would make the venue refuse the whole batch.
fn perp_cancels(ctx: &Ctx, open: &[Value]) -> (Vec<Cancel>, usize) {
    let cancels: Vec<Cancel> = open
        .iter()
        .filter_map(|order| {
            let asset = ctx.registry.index_of(string(order, "coin")?);
            (asset != PC_ASSET_NONE).then_some(Cancel {
                a: asset,
                o: order.get("oid")?.as_u64()?,
            })
        })
        .collect();
    let skipped = open.len() - cancels.len();
    (cancels, skipped)
}

/// Cancels every resting perp order. The venue has no cancel-all action, so the open orders
/// are read back and cancelled as one batch.
pub async fn cancel_all(session: Arc<Session>, ctx: Ctx, req_id: u64) {
    if ctx.registry.is_empty() {
        return ctx.events.push(PcEvent::error(-7, "cancel all: the market list has not loaded yet", req_id));
    }
    let body = json!({"type": "openOrders", "user": session.master_address()});
    let open: Vec<Value> = match ctx.info(body, req_id).await {
        Ok(open) => open,
        Err(message) => return ctx.events.push(PcEvent::error(-7, &message, req_id)),
    };
    let (cancels, skipped) = perp_cancels(&ctx, &open);
    if skipped > 0 {
        let note = format!("cancel all: {skipped} order(s) on spot or builder markets were left open");
        ctx.events.push(PcEvent::error(1, &note, req_id));
    }
    if cancels.is_empty() {
        return ctx.events.push(PcEvent::error(0, "no open orders to cancel", req_id));
    }
    cancel(&session, &ctx, req_id, cancels).await
}

/// Reports an action whose reply is a bare ok or refusal: code 0 on success, -8 when the
/// venue refused, -6 when the request itself failed.
fn report(ctx: &Ctx, req_id: u64, outcome: Result<Value, String>, done: &str) {
    let event = match &outcome {
        Ok(response) => match refusal(response) {
            Some(reason) => PcEvent::error(-8, reason, req_id),
            None => PcEvent::error(0, done, req_id),
        },
        Err(message) => PcEvent::error(-6, message, req_id),
    };
    ctx.events.push(event);
}

pub async fn set_leverage(
    session: Arc<Session>,
    ctx: Ctx,
    req_id: u64,
    asset: u32,
    is_cross: bool,
    leverage: u32,
) {
    let action = LeverageAction {
        typ: "updateLeverage",
        asset,
        is_cross,
        leverage,
    };
    report(&ctx, req_id, send(&session, &ctx, req_id, action).await, "leverage updated");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_array_maps_element_by_element() {
        let orders = json!({"status": "ok", "response": {"type": "order", "data": {"statuses": [
            {"resting": {"oid": 77738308}},
            {"filled": {"totalSz": "0.02", "avgPx": "1891.4", "oid": 77747314}},
            {"error": "Order must have minimum value of $10."},
            "waitingForFill", "waitingForTrigger"]}}});
        let acks = batch_acks(&orders, 5, order_ack);
        let statuses: Vec<u16> = acks.iter().map(|a| a.status).collect();
        assert_eq!(
            statuses,
            [PC_ACK_RESTING, PC_ACK_FILLED, PC_ACK_ERR, PC_ACK_WAITING_FOR_FILL, PC_ACK_WAITING_FOR_TRIGGER]
        );
        assert_eq!((acks[0].oid, acks[1].oid), (77738308, 77747314));
        assert_eq!((acks[1].filled_sz, acks[1].avg_px), (2_000_000, 189_140_000_000));
        assert!(acks[2].err.contains("minimum value"));

        let cancels = json!({"status": "ok", "response": {"type": "cancel", "data": {"statuses": [
            "success", {"error": "Order was never placed, already canceled, or filled."}]}}});
        let acks = batch_acks(&cancels, 2, cancel_ack);
        assert_eq!((acks[0].status, acks[1].status), (PC_ACK_SUCCESS, PC_ACK_ERR));
    }

    #[test]
    fn whole_batch_outcomes_are_replicated_for_every_request() {
        let refused = json!({"status": "err", "response": "L1 error: does not exist."});
        let acks = batch_acks(&refused, 3, order_ack);
        assert_eq!(acks.len(), 3);
        assert!(acks.iter().all(|a| a.status == PC_ACK_ERR && a.err.contains("does not exist")));
        assert_eq!(refusal(&refused), Some("L1 error: does not exist."));

        let batch_error = json!({"status": "ok", "response": {"type": "order",
            "data": {"status": {"error": "Order would have immediately matched"}}}});
        let acks = batch_acks(&batch_error, 2, order_ack);
        assert_eq!(acks.len(), 2);
        assert!(acks.iter().all(|a| a.status == PC_ACK_ERR && a.err.contains("immediately matched")));

        let plain_ok = json!({"status": "ok", "response": {"type": "default"}});
        assert_eq!(batch_acks(&plain_ok, 1, order_ack)[0].status, PC_ACK_SUCCESS);
        assert_eq!(refusal(&plain_ok), None);
    }

    #[test]
    fn cancel_all_leaves_out_orders_it_has_no_asset_id_for() {
        let ctx = Ctx::for_tests(&["BTC", "ETH"]);
        let open = [
            json!({"coin": "ETH", "oid": 11, "side": "B", "limitPx": "1", "sz": "1", "timestamp": 1}),
            json!({"coin": "@107", "oid": 12, "side": "A", "limitPx": "1", "sz": "1", "timestamp": 1}),
            json!({"coin": "xyz:GOLD", "oid": 13, "side": "A", "limitPx": "1", "sz": "1", "timestamp": 1}),
        ];
        let (cancels, skipped) = perp_cancels(&ctx, &open);
        assert_eq!(skipped, 2);
        assert_eq!(cancels.iter().map(|c| (c.a, c.o)).collect::<Vec<_>>(), [(1, 11)]);
    }

    #[test]
    fn an_over_long_venue_error_is_still_a_terminated_string() {
        let event = Ack::error(&"x".repeat(500)).event(7, 3);
        let err = unsafe { event.u.ack.err };
        assert_eq!((event.kind, event.req_id, event.asset), (PC_EV_ORDER_ACK, 7, 3));
        assert_eq!(err[PC_ERR_LEN - 1], 0);
        assert_eq!(err.iter().take_while(|c| **c != 0).count(), PC_ERR_LEN - 1);
    }
}
