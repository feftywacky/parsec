//! One-shot `/info` pulls behind `pc_fetch`. Results arrive as ordinary events carrying the
//! caller's `req_id`. Account-scoped queries take the MASTER address: the agent owns nothing,
//! so querying with it reads back an empty account rather than an error.
use crate::codec::decimal::scaled;
use crate::codec::info;
use crate::ffi::queue::EventQueue;
use crate::ffi::types::*;
use crate::transport::http::HttpClient;
use crate::universe::SharedRegistry;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

/// What every network task needs: the HTTP client, the event queue and the asset registry.
#[derive(Clone)]
pub struct Ctx {
    pub http: HttpClient,
    pub events: EventQueue,
    pub registry: SharedRegistry,
}

impl Ctx {
    /// The asset id of a listed perp. `None` for anything else -- spot pairs ("@107"),
    /// builder-deployed markets ("dex:COIN"), outcome tokens -- which this client does not
    /// trade and must not fold into perp history. Before `meta` loads nothing is filtered.
    pub fn perp(&self, coin: &str) -> Option<u32> {
        let asset = self.registry.index_of(coin);
        (asset != PC_ASSET_NONE || self.registry.is_empty()).then_some(asset)
    }

    /// POSTs `/info` and decodes the reply; a 429 surfaces as a `PC_EV_RATE` event per retry.
    pub(crate) async fn info<T: DeserializeOwned>(&self, body: Value, req_id: u64) -> Result<T, String> {
        let name = body["type"].as_str().unwrap_or("info").to_string();
        let value = self
            .http
            .post_with_retry("/info", &body, |wait_ms| {
                self.events.push(PcEvent::rate(-1, wait_ms, req_id))
            })
            .await
            .map_err(|e| format!("{name} fetch failed: {e}"))?;
        serde_json::from_value(value).map_err(|e| format!("{name} decode failed: {e}"))
    }

    #[cfg(test)]
    pub(crate) fn for_tests(names: &[&str]) -> Self {
        Self {
            http: HttpClient::new(false).unwrap(),
            events: EventQueue::new(256),
            registry: crate::universe::test_registry(names),
        }
    }
}

/// Runs one `pc_fetch`. `master` is `None` until a keystore is unlocked.
pub async fn dispatch(
    what: u32,
    coin: Option<String>,
    interval: u8,
    req_id: u64,
    ctx: Ctx,
    master: Option<String>,
) {
    let outcome = match (what, master.as_deref()) {
        (PC_FETCH_META, _) => fetch_meta(&ctx, req_id).await,
        (PC_FETCH_CANDLE_SNAPSHOT, _) => fetch_candles(&ctx, coin, interval, req_id).await,
        (PC_FETCH_CLEARINGHOUSE_STATE..=PC_FETCH_SPOT_STATE, None) => {
            Err("sign in first: this request needs the account's address".to_string())
        }
        (PC_FETCH_CLEARINGHOUSE_STATE, Some(user)) => ctx
            .info(json!({"type": "clearinghouseState", "user": user}), req_id)
            .await
            .map(|state| push_clearinghouse_state(&ctx, &state, req_id)),
        (PC_FETCH_OPEN_ORDERS, Some(user)) => fetch_open_orders(&ctx, user, req_id).await,
        (PC_FETCH_USER_FILLS, Some(user)) => ctx
            .info(json!({"type": "userFills", "user": user, "aggregateByTime": false}), req_id)
            .await
            .map(|fills| push_fills(&ctx, fills, req_id, PC_F_SNAPSHOT)),
        (PC_FETCH_USER_FUNDING, Some(user)) => fetch_user_funding(&ctx, user, req_id).await,
        (PC_FETCH_HISTORICAL_ORDERS, Some(user)) => fetch_historical_orders(&ctx, user, req_id).await,
        (PC_FETCH_ACTIVE_ASSET_DATA, Some(user)) => fetch_asset_data(&ctx, user, coin, req_id).await,
        (PC_FETCH_USER_RATE_LIMIT, Some(user)) => ctx
            .info::<info::UserRateLimit>(json!({"type": "userRateLimit", "user": user}), req_id)
            .await
            .map(|limit| ctx.events.push(PcEvent::rate(limit.remaining(), 0, req_id))),
        (PC_FETCH_USER_FEES, Some(user)) => fetch_user_fees(&ctx, user, req_id).await,
        (PC_FETCH_SPOT_STATE, Some(user)) => fetch_spot_state(&ctx, user, req_id).await,
        (other, _) => Err(format!("pc_fetch: unknown request {other}")),
    };
    if let Err(message) = outcome {
        ctx.events.push(PcEvent::error(-4, &message, req_id));
    }
}

async fn fetch_meta(ctx: &Ctx, req_id: u64) -> Result<(), String> {
    let meta: info::Meta = ctx.info(json!({"type": "meta", "dex": ""}), req_id).await?;
    ctx.registry.set(&meta);
    let message = format!("meta fetched: {} assets", meta.universe.len());
    ctx.events.push(PcEvent::error(0, &message, req_id));
    Ok(())
}

async fn fetch_candles(ctx: &Ctx, coin: Option<String>, interval: u8, req_id: u64) -> Result<(), String> {
    let coin = coin.ok_or("a candle snapshot needs a coin")?;
    let (_, name, width_ms) = *VENUE_INTERVALS
        .iter()
        .find(|(id, ..)| *id == interval)
        .ok_or_else(|| format!("the venue serves no candles for interval id {interval}"))?;
    let end = crate::ffi::actions::now_ms();
    // The venue returns at most 5000 candles per request.
    let start = end.saturating_sub(width_ms * 5000);
    let candles: Vec<info::Candle> = ctx
        .info(
            json!({"type": "candleSnapshot",
                   "req": {"coin": coin, "interval": name, "startTime": start, "endTime": end}}),
            req_id,
        )
        .await?;
    let asset = ctx.registry.index_of(&coin);
    let n = candles.len();
    let run = candles
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let candle = PcCandle {
                open_ms: c.open_ms,
                close_ms: c.close_ms,
                o: scaled(&c.open),
                h: scaled(&c.high),
                l: scaled(&c.low),
                c: scaled(&c.close),
                v: scaled(&c.volume),
                n: c.trade_count,
                interval,
            };
            PcEvent::new(PC_EV_CANDLE, asset, c.close_ms, req_id, PcEventUnion { candle })
                .flagged(run_flags(i, n))
        })
        .collect();
    ctx.events.push_run(run);
    Ok(())
}

/// Emits one account snapshot: a `PC_EV_POSITION` per position, closed by `PC_EV_ACCOUNT`,
/// bracketed BEGIN..END so the consumer swaps its portfolio in one step. Shared by the REST
/// pull and the user socket's `clearinghouseState` pushes.
pub(crate) fn push_clearinghouse_state(ctx: &Ctx, state: &info::ClearinghouseState, req_id: u64) {
    let mut run: Vec<PcEvent> = state
        .asset_positions
        .iter()
        .filter_map(|entry| {
            let p = &entry.position;
            let asset = ctx.perp(&p.coin)?;
            let position = PcPosition {
                szi: scaled(&p.szi),
                entry_px: p.entry_px.as_deref().map_or(0, scaled),
                liq_px: p.liquidation_px.as_deref().map_or(0, scaled),
                position_value: scaled(&p.position_value),
                unrealized_pnl: scaled(&p.unrealized_pnl),
                margin_used: scaled(&p.margin_used),
                // Since this position opened -- `allTime` spans every position ever held.
                cum_funding: scaled(&p.cum_funding.since_open),
                roe_bps: (scaled(&p.return_on_equity) / 10_000) as i32,
                leverage: p.leverage.value,
                is_cross: (p.leverage.kind == "cross") as u8,
            };
            Some(PcEvent::new(PC_EV_POSITION, asset, state.time, req_id, PcEventUnion { position }))
        })
        .collect();
    let account = PcAccount {
        account_value: scaled(&state.margin_summary.account_value),
        cross_account_value: scaled(&state.cross_margin_summary.account_value),
        total_margin_used: scaled(&state.margin_summary.total_margin_used),
        total_ntl_pos: scaled(&state.margin_summary.total_ntl_pos),
        withdrawable: scaled(&state.withdrawable),
        cross_maintenance_margin: scaled(&state.cross_maintenance_margin_used),
    };
    run.push(PcEvent::new(PC_EV_ACCOUNT, PC_ASSET_NONE, state.time, req_id, PcEventUnion { account }));
    let n = run.len();
    for (i, event) in run.iter_mut().enumerate() {
        event.flags = run_flags(i, n);
    }
    ctx.events.push_run(run);
}

/// An order row from `frontendOpenOrders` or `historicalOrders`. The order type string
/// ("Take Profit Market", "Stop Limit", ...) is the only place the venue names the trigger
/// leg and whether it converts to a market order.
fn order_update(order: &info::Order, status: u16) -> PcOrderUpdate {
    let tpsl = match (order.is_trigger, order.order_type.contains("Take Profit")) {
        (false, _) => PC_TPSL_NONE,
        (true, true) => PC_TPSL_TP,
        (true, false) => PC_TPSL_SL,
    };
    PcOrderUpdate {
        oid: order.oid,
        status,
        px: scaled(&order.limit_px),
        sz: scaled(&order.sz),
        orig_sz: scaled(&order.orig_sz),
        trigger_px: if order.is_trigger { scaled(&order.trigger_px) } else { 0 },
        is_buy: (order.side == "B") as u8,
        reduce_only: order.reduce_only as u8,
        is_trigger: order.is_trigger as u8,
        tpsl,
        is_market_trigger: (order.is_trigger && order.order_type.ends_with("Market")) as u8,
    }
}

/// Pushes `rows` as one BEGIN..END run of order updates.
fn push_orders(ctx: &Ctx, rows: Vec<(u32, u64, PcOrderUpdate)>, req_id: u64, extra_flags: u16) {
    let n = rows.len();
    let run = rows
        .into_iter()
        .enumerate()
        .map(|(i, (asset, time, order_update))| {
            PcEvent::new(PC_EV_ORDER_UPDATE, asset, time, req_id, PcEventUnion { order_update })
                .flagged(run_flags(i, n) | extra_flags)
        })
        .collect();
    ctx.events.push_run(run);
}

async fn fetch_open_orders(ctx: &Ctx, user: &str, req_id: u64) -> Result<(), String> {
    let orders: Vec<info::Order> =
        ctx.info(json!({"type": "frontendOpenOrders", "user": user}), req_id).await?;
    let mut rows: Vec<_> = orders
        .iter()
        .filter_map(|o| Some((ctx.perp(&o.coin)?, o.timestamp, order_update(o, PC_ORD_OPEN))))
        .collect();
    if rows.is_empty() {
        // "Nothing is resting" must still arrive as a run, or a consumer that rebuilds its
        // list from these could never learn the last order is gone. `oid` 0 marks it.
        rows.push((PC_ASSET_NONE, 0, order_update(&info::Order::default(), PC_ORD_UNKNOWN)));
    }
    push_orders(ctx, rows, req_id, 0);
    Ok(())
}

async fn fetch_historical_orders(ctx: &Ctx, user: &str, req_id: u64) -> Result<(), String> {
    let mut entries: Vec<info::HistoricalOrder> =
        ctx.info(json!({"type": "historicalOrders", "user": user}), req_id).await?;
    // The venue answers newest first; consumers keep a bounded log of the latest rows, so
    // replay in time order or the newest would be the ones that fall off.
    entries.sort_by_key(|entry| entry.status_timestamp);
    let rows = entries
        .iter()
        .filter_map(|entry| {
            let status = info::order_status_code(&entry.status);
            Some((ctx.perp(&entry.order.coin)?, entry.status_timestamp, order_update(&entry.order, status)))
        })
        .collect();
    push_orders(ctx, rows, req_id, PC_F_HISTORICAL);
    Ok(())
}

/// The venue's `dir` string says what a fill did to the position, which the side alone cannot.
fn dir_code(dir: &str) -> u8 {
    match dir {
        "Open Long" => PC_DIR_OPEN_LONG,
        "Close Long" => PC_DIR_CLOSE_LONG,
        "Open Short" => PC_DIR_OPEN_SHORT,
        "Close Short" => PC_DIR_CLOSE_SHORT,
        "Long > Short" => PC_DIR_LONG_TO_SHORT,
        "Short > Long" => PC_DIR_SHORT_TO_LONG,
        "Buy" => PC_DIR_BUY,
        "Sell" => PC_DIR_SELL,
        other if other.starts_with("Liquidated") || other.starts_with("Auto-Deleveraged") => {
            PC_DIR_LIQUIDATION
        }
        _ => PC_DIR_UNKNOWN,
    }
}

/// Emits perp fills oldest first, whatever order the venue sent them in (REST answers newest
/// first). Shared by the REST backfill and the user socket.
pub(crate) fn push_fills(ctx: &Ctx, mut fills: Vec<info::Fill>, req_id: u64, flags: u16) {
    fills.sort_by_key(|f| (f.time, f.tid));
    let run = fills
        .iter()
        .filter_map(|f| {
            let fill = PcFill {
                oid: f.oid,
                tid: f.tid,
                px: scaled(&f.px),
                qty: scaled(&f.sz),
                fee: scaled(&f.fee),
                closed_pnl: scaled(&f.closed_pnl),
                is_buy: (f.side == "B") as u8,
                is_taker: f.crossed as u8,
                dir: dir_code(&f.dir),
            };
            let event = PcEvent::new(PC_EV_FILL, ctx.perp(&f.coin)?, f.time, req_id, PcEventUnion { fill });
            Some(event.flagged(flags))
        })
        .collect();
    ctx.events.push_run(run);
}

pub(crate) fn funding_event(
    ctx: &Ctx,
    entry: &info::FundingEntry,
    req_id: u64,
    flags: u16,
) -> Option<PcEvent> {
    let funding = PcFunding {
        usdc: scaled(&entry.delta.usdc),
        szi: scaled(&entry.delta.szi),
        rate_1e8: scaled(&entry.delta.funding_rate),
        n_samples: entry.delta.n_samples.unwrap_or(0),
    };
    let asset = ctx.perp(&entry.delta.coin)?;
    Some(PcEvent::new(PC_EV_FUNDING, asset, entry.time, req_id, PcEventUnion { funding }).flagged(flags))
}

/// Thirty days of funding payments. A time-ranged query returns at most 500 rows, oldest
/// first, so the window is walked forward from each page's last timestamp -- one request
/// would silently omit the most recent payments on any account with a few positions.
async fn fetch_user_funding(ctx: &Ctx, user: &str, req_id: u64) -> Result<(), String> {
    const PAGE: usize = 500;
    let end = crate::ffi::actions::now_ms();
    let mut start = end.saturating_sub(30 * 24 * 60 * 60 * 1000);
    for _ in 0..12 {
        let page: Vec<info::FundingEntry> = ctx
            .info(
                json!({"type": "userFunding", "user": user, "startTime": start, "endTime": end}),
                req_id,
            )
            .await?;
        ctx.events.push_run(
            page.iter().filter_map(|entry| funding_event(ctx, entry, req_id, PC_F_SNAPSHOT)).collect(),
        );
        let Some(last) = page.last().filter(|_| page.len() >= PAGE) else { break };
        // Re-request the last timestamp (several coins settle in the same millisecond and
        // the page may have split them; consumers dedupe) unless that would not advance.
        start = if last.time > start { last.time } else { last.time + 1 };
    }
    Ok(())
}

async fn fetch_asset_data(ctx: &Ctx, user: &str, coin: Option<String>, req_id: u64) -> Result<(), String> {
    let coin = coin.ok_or("activeAssetData needs a coin")?;
    let data: info::ActiveAssetData =
        ctx.info(json!({"type": "activeAssetData", "user": user, "coin": coin}), req_id).await?;
    let asset_data = PcAssetData {
        max_trade_buy: scaled(&data.max_trade_szs[0]),
        max_trade_sell: scaled(&data.max_trade_szs[1]),
        avail_buy: scaled(&data.available_to_trade[0]),
        avail_sell: scaled(&data.available_to_trade[1]),
        mark: scaled(&data.mark_px),
        leverage: data.leverage.value,
        is_cross: (data.leverage.kind == "cross") as u8,
    };
    let asset = ctx.registry.index_of(&coin);
    ctx.events.push(PcEvent::new(PC_EV_ASSET_DATA, asset, 0, req_id, PcEventUnion { asset_data }));
    Ok(())
}

async fn fetch_user_fees(ctx: &Ctx, user: &str, req_id: u64) -> Result<(), String> {
    let fees: info::UserFees = ctx.info(json!({"type": "userFees", "user": user}), req_id).await?;
    let fee_rates = PcFeeRates {
        maker_rate: scaled(&fees.user_add_rate),
        taker_rate: scaled(&fees.user_cross_rate),
    };
    ctx.events.push(PcEvent::new(PC_EV_FEE_RATES, PC_ASSET_NONE, 0, req_id, PcEventUnion { fee_rates }));
    Ok(())
}

/// The account's USDC spot row. A missing row is a zero balance, not an error, and is still
/// reported so the UI can stop showing the figure as pending.
async fn fetch_spot_state(ctx: &Ctx, user: &str, req_id: u64) -> Result<(), String> {
    let state: info::SpotClearinghouseState =
        ctx.info(json!({"type": "spotClearinghouseState", "user": user}), req_id).await?;
    let usdc = state.balances.iter().find(|b| b.coin == "USDC");
    let spot = PcSpot {
        total: usdc.map_or(0, |b| scaled(&b.total)),
        hold: usdc.map_or(0, |b| scaled(&b.hold)),
    };
    ctx.events.push(PcEvent::new(PC_EV_SPOT_BALANCE, PC_ASSET_NONE, 0, req_id, PcEventUnion { spot }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_documented_fill_direction_has_a_code() {
        for (dir, code) in [
            ("Open Long", PC_DIR_OPEN_LONG),
            ("Close Short", PC_DIR_CLOSE_SHORT),
            ("Long > Short", PC_DIR_LONG_TO_SHORT),
            ("Short > Long", PC_DIR_SHORT_TO_LONG),
            ("Liquidated Cross", PC_DIR_LIQUIDATION),
            ("Auto-Deleveraged Long", PC_DIR_LIQUIDATION),
            ("Something New", PC_DIR_UNKNOWN),
        ] {
            assert_eq!(dir_code(dir), code, "{dir}");
        }
    }

    #[test]
    fn the_order_type_string_names_the_trigger_leg() {
        let order = |is_trigger, order_type: &str| info::Order {
            is_trigger,
            order_type: order_type.to_string(),
            trigger_px: "95".to_string(),
            ..Default::default()
        };
        let take_profit = order_update(&order(true, "Take Profit Market"), PC_ORD_OPEN);
        assert_eq!((take_profit.tpsl, take_profit.is_market_trigger), (PC_TPSL_TP, 1));
        assert_eq!(take_profit.trigger_px, 9_500_000_000);
        let stop = order_update(&order(true, "Stop Limit"), PC_ORD_OPEN);
        assert_eq!((stop.tpsl, stop.is_market_trigger), (PC_TPSL_SL, 0));
        let plain = order_update(&order(false, "Market"), PC_ORD_FILLED);
        assert_eq!((plain.tpsl, plain.is_market_trigger, plain.trigger_px), (PC_TPSL_NONE, 0, 0));
    }

    #[test]
    fn positions_in_unlisted_markets_are_left_out_of_the_account_run() {
        let ctx = Ctx::for_tests(&["BTC"]);
        let position = |coin: &str| json!({"position": {"coin": coin,
            "cumFunding": {"sinceOpen": "-1.5"}, "entryPx": "100", "liquidationPx": null,
            "leverage": {"type": "cross", "value": 5}, "marginUsed": "20", "positionValue": "100",
            "returnOnEquity": "0.25", "szi": "-1", "unrealizedPnl": "5"}, "type": "oneWay"});
        let summary = json!({"accountValue": "50", "totalMarginUsed": "20", "totalNtlPos": "100"});
        let state: info::ClearinghouseState = serde_json::from_value(json!({
            "assetPositions": [position("BTC"), position("xyz:GOLD")],
            "crossMaintenanceMarginUsed": "2", "crossMarginSummary": summary,
            "marginSummary": summary, "time": 9, "withdrawable": "30"}))
        .unwrap();
        push_clearinghouse_state(&ctx, &state, 4);

        let first = ctx.events.pop().unwrap();
        let last = ctx.events.pop().unwrap();
        assert!(ctx.events.pop().is_none());
        assert_eq!((first.kind, first.flags), (PC_EV_POSITION, PC_F_SNAPSHOT | PC_F_SNAPSHOT_BEGIN));
        assert_eq!((last.kind, last.flags), (PC_EV_ACCOUNT, PC_F_SNAPSHOT | PC_F_SNAPSHOT_END));
        let position = unsafe { first.u.position };
        assert_eq!((position.szi, position.roe_bps, position.liq_px), (-100_000_000, 2500, 0));
        assert_eq!(position.cum_funding, -150_000_000);
    }
}
