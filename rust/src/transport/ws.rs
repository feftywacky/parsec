//! The market-data WebSocket: bbo, the `l2` diff book, trades, asset context and candles for
//! whatever the engine subscribes. Reconnects with jittered backoff and replays every live
//! subscription; `PC_EV_CONN` carries connection state and ping round trips.
use crate::codec::{integer, number, string};
use crate::ffi::{queue::EventQueue, types::*};
use crate::transport::backoff::Backoff;
use crate::universe::SharedRegistry;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

pub(crate) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub(crate) fn endpoint(mainnet: bool) -> &'static str {
    if mainnet {
        "wss://api.hyperliquid.xyz/ws"
    } else {
        "wss://api.hyperliquid-testnet.xyz/ws"
    }
}

pub(crate) async fn send(socket: &mut Socket, method: &str, subscription: &Value) -> bool {
    let request = json!({"method": method, "subscription": subscription});
    socket.send(Message::Text(request.to_string())).await.is_ok()
}

/// Ping bookkeeping shared by both sockets. Protocol pings double as the latency probe; a
/// socket is declared dead after `teardown` unanswered pings or 60 s of total silence (the
/// venue itself drops a connection it has not written to for 60 s).
pub(crate) struct Heartbeat {
    teardown: u32,
    outstanding: u32,
    sent_at: Option<Instant>,
    last_message: Instant,
}

impl Heartbeat {
    pub(crate) fn new(teardown: u32) -> Self {
        Self {
            teardown,
            outstanding: 0,
            sent_at: None,
            last_message: Instant::now(),
        }
    }

    /// Sends a ping; false means the connection should be torn down.
    pub(crate) async fn ping(&mut self, socket: &mut Socket) -> bool {
        if self.outstanding >= self.teardown
            || self.last_message.elapsed() > Duration::from_secs(60)
            || socket.send(Message::Ping(Vec::new())).await.is_err()
        {
            return false;
        }
        // Pongs are not matched to pings, so only the oldest unanswered one is timed.
        self.sent_at.get_or_insert_with(Instant::now);
        self.outstanding += 1;
        true
    }

    pub(crate) fn on_message(&mut self) {
        self.last_message = Instant::now();
    }

    /// Returns the round trip in microseconds if a ping was outstanding.
    pub(crate) fn on_pong(&mut self) -> Option<u32> {
        self.on_message();
        self.outstanding = 0;
        let sent = self.sent_at.take()?;
        Some(sent.elapsed().as_micros().min(u32::MAX as u128) as u32)
    }
}

/// One `pc_subscribe` / `pc_unsubscribe` call. `interval` applies to the candle stream,
/// `n_sig_figs` / `mantissa` (None = the venue's native tick) to the book.
pub struct Subscription {
    pub coin: String,
    pub mask: u32,
    pub interval: u8,
    pub n_sig_figs: Option<u8>,
    pub mantissa: Option<u8>,
}

pub enum Command {
    Subscribe(Subscription),
    Unsubscribe(Subscription),
}

/// The wire subscriptions a request expands to. The venue matches an unsubscribe against the
/// exact payload, so both directions are built here.
fn payloads(sub: &Subscription) -> Vec<Value> {
    let coin = &sub.coin;
    let mut out = Vec::new();
    if sub.mask & PC_STREAM_BBO != 0 {
        out.push(json!({"type": "bbo", "coin": coin}));
    }
    if sub.mask & PC_STREAM_L2 != 0 {
        // The diff-based book: one 20-level snapshot, then a diff every ~0.5 s. The plain
        // `l2Book` snapshot feed only refreshes every ~12 s.
        out.push(json!({"type": "l2", "c": coin, "s": sub.n_sig_figs, "m": sub.mantissa}));
    }
    if sub.mask & PC_STREAM_TRADES != 0 {
        out.push(json!({"type": "trades", "coin": coin}));
    }
    if sub.mask & PC_STREAM_ASSET_CTX != 0 {
        out.push(json!({"type": "activeAssetCtx", "coin": coin}));
    }
    if sub.mask & PC_STREAM_CANDLE != 0 {
        if let Some((_, name, _)) = VENUE_INTERVALS.iter().find(|(id, ..)| *id == sub.interval) {
            out.push(json!({"type": "candle", "coin": coin, "interval": name}));
        }
    }
    out
}

/// Remembers recent trade ids: every `trades` subscribe replays the last prints, so a
/// reconnect would otherwise duplicate the tail of the tape.
#[derive(Default)]
struct TradeDedupe {
    seen: HashSet<u64>,
    order: VecDeque<u64>,
}

impl TradeDedupe {
    fn is_new(&mut self, tid: u64) -> bool {
        if tid == 0 {
            return true;
        }
        if !self.seen.insert(tid) {
            return false;
        }
        self.order.push_back(tid);
        if self.order.len() > 256 {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }
}

/// One coin's book as maintained from the `l2` feed: bids descending, asks ascending.
#[derive(Default)]
struct Book {
    sides: [Vec<PcLevel>; 2],
    time: u64,
}

impl Book {
    fn from_snapshot(snapshot: &Value) -> Option<Self> {
        let levels = snapshot.get("levels")?.as_array()?;
        let side = |i: usize| -> Vec<PcLevel> {
            levels
                .get(i)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|level| PcLevel {
                    px: number(level, "px"),
                    sz: number(level, "sz"),
                })
                .collect()
        };
        let book = Self {
            sides: [side(0), side(1)],
            time: integer(snapshot, "time").unwrap_or(0),
        };
        book.is_consistent().then_some(book)
    }

    /// Applies one diff: drop the levels at the `r` indexes of the previous book, then insert
    /// or replace the `l` levels by price. False means the diff does not fit this book.
    fn apply(&mut self, diff: &Value) -> bool {
        for (i, side) in self.sides.iter_mut().enumerate() {
            let mut removed: Vec<usize> = diff["r"][i]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|index| index.as_u64().map(|v| v as usize))
                .collect();
            removed.sort_unstable();
            removed.dedup();
            for &index in removed.iter().rev() {
                if index >= side.len() {
                    return false;
                }
                side.remove(index);
            }
            // Negating bid prices lets one ascending search serve both sides.
            let key = |px: i64| if i == 0 { -px } else { px };
            for update in diff["l"][i].as_array().into_iter().flatten() {
                let level = PcLevel {
                    px: number(update, "p"),
                    sz: number(update, "s"),
                };
                match (side.binary_search_by_key(&key(level.px), |l| key(l.px)), level.sz > 0) {
                    (Ok(at), true) => side[at] = level,
                    (Ok(at), false) => drop(side.remove(at)),
                    (Err(at), true) => side.insert(at, level),
                    (Err(_), false) => {}
                }
            }
        }
        self.time = integer(diff, "t").unwrap_or(self.time);
        self.is_consistent()
    }

    /// Strictly ordered, positive, uncrossed and of plausible depth. Diffs carry no sequence
    /// number, so this is how a missed or foreign diff is noticed.
    fn is_consistent(&self) -> bool {
        let ordered = |side: &[PcLevel], ascending: bool| {
            side.iter().all(|l| l.px > 0 && l.sz > 0)
                && side.windows(2).all(|w| (w[0].px < w[1].px) == ascending && w[0].px != w[1].px)
        };
        let [bids, asks] = &self.sides;
        let crossed = matches!((bids.first(), asks.first()), (Some(b), Some(a)) if b.px >= a.px);
        ordered(bids, false)
            && ordered(asks, true)
            && !crossed
            && bids.len().max(asks.len()) <= 2 * PC_MAX_LEVELS
    }

    fn event(&self, asset: u32) -> PcEvent {
        let mut l2 = PcL2 {
            n_bid: self.sides[0].len().min(PC_MAX_LEVELS) as u8,
            n_ask: self.sides[1].len().min(PC_MAX_LEVELS) as u8,
            bids: [PcLevel::default(); PC_MAX_LEVELS],
            asks: [PcLevel::default(); PC_MAX_LEVELS],
        };
        l2.bids[..l2.n_bid as usize].copy_from_slice(&self.sides[0][..l2.n_bid as usize]);
        l2.asks[..l2.n_ask as usize].copy_from_slice(&self.sides[1][..l2.n_ask as usize]);
        PcEvent::new(PC_EV_L2_BOOK, asset, self.time, 0, PcEventUnion { l2 })
    }
}

/// A compressed diff is base64 of raw DEFLATE (no zlib header) over the diff's JSON.
fn inflate_diff(encoded: &str) -> Option<Value> {
    let compressed = BASE64.decode(encoded).ok()?;
    let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(&compressed, 1 << 20).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Decodes venue messages into events. Holds the per-coin books and the trade dedupe window,
/// both of which must outlive a single message.
struct Feed {
    events: EventQueue,
    registry: SharedRegistry,
    seen_trades: TradeDedupe,
    books: HashMap<String, Book>,
}

impl Feed {
    /// Handles one text frame. Returns a coin whose book must be re-snapshotted because a
    /// diff did not apply cleanly.
    fn on_text(&mut self, text: &str) -> Option<String> {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            // The venue greets a new connection with a bare, non-JSON line.
            if !text.starts_with("Websocket connection") {
                self.events.push(PcEvent::error(-4, "non-JSON frame from venue", 0));
            }
            return None;
        };
        let data = message.get("data").unwrap_or(&Value::Null);
        let asset = |coin: &str| self.registry.index_of(coin);
        let coin = string(data, "coin").or_else(|| string(data, "s")).unwrap_or("");
        let time = integer(data, "time").unwrap_or(0);
        match string(&message, "channel").unwrap_or("") {
            "l2" => return self.on_l2(data),
            "bbo" => {
                let level = |i: usize| {
                    data.get("bbo")?.get(i).filter(|l| !l.is_null()).map(|l| PcLevel {
                        px: number(l, "px"),
                        sz: number(l, "sz"),
                    })
                };
                let (bid, ask) = (level(0), level(1));
                let bbo = PcBbo {
                    bid: bid.unwrap_or_default(),
                    ask: ask.unwrap_or_default(),
                    has_bid: bid.is_some(),
                    has_ask: ask.is_some(),
                };
                self.events
                    .push(PcEvent::new(PC_EV_BBO, asset(coin), time, 0, PcEventUnion { bbo }));
            }
            // `data` is an array here, so the coin is read from each print.
            "trades" => {
                for print in data.as_array().into_iter().flatten() {
                    let tid = integer(print, "tid").unwrap_or(0);
                    if !self.seen_trades.is_new(tid) {
                        continue;
                    }
                    let time_ms = integer(print, "time").unwrap_or(0);
                    let trade = PcTrade {
                        px: number(print, "px"),
                        sz: number(print, "sz"),
                        tid,
                        time_ms,
                        is_buy: (string(print, "side") == Some("B")) as u8,
                    };
                    let asset = self.registry.index_of(string(print, "coin").unwrap_or(""));
                    self.events
                        .push(PcEvent::new(PC_EV_TRADE, asset, time_ms, 0, PcEventUnion { trade }));
                }
            }
            "activeAssetCtx" => {
                let ctx = data.get("ctx").unwrap_or(&Value::Null);
                let asset_ctx = PcAssetCtx {
                    mark: number(ctx, "markPx"),
                    oracle: number(ctx, "oraclePx"),
                    mid: number(ctx, "midPx"),
                    prev_day: number(ctx, "prevDayPx"),
                    day_ntl_vlm: number(ctx, "dayNtlVlm"),
                    open_interest: number(ctx, "openInterest"),
                    funding_1e8: number(ctx, "funding"),
                };
                // The payload has no timestamp of its own; stamp it on arrival.
                let now = crate::ffi::actions::now_ms();
                self.events.push(PcEvent::new(
                    PC_EV_ASSET_CTX,
                    asset(coin),
                    now,
                    0,
                    PcEventUnion { asset_ctx },
                ));
            }
            "candle" => {
                let interval = VENUE_INTERVALS
                    .iter()
                    .find(|(_, name, _)| Some(*name) == string(data, "i"))
                    .map(|(id, ..)| *id);
                if let Some(interval) = interval {
                    let open_ms = integer(data, "t").unwrap_or(0);
                    let close_ms = integer(data, "T").unwrap_or(open_ms);
                    let candle = PcCandle {
                        open_ms,
                        close_ms,
                        o: number(data, "o"),
                        h: number(data, "h"),
                        l: number(data, "l"),
                        c: number(data, "c"),
                        v: number(data, "v"),
                        n: integer(data, "n").unwrap_or(0) as u32,
                        interval,
                    };
                    self.events.push(PcEvent::new(
                        PC_EV_CANDLE,
                        asset(coin),
                        close_ms,
                        0,
                        PcEventUnion { candle },
                    ));
                }
            }
            "error" => {
                let reason = data.as_str().unwrap_or("unknown market-socket error");
                // Replaying a subscription the venue still holds is harmless.
                if !reason.starts_with("Already ") {
                    self.events.push(PcEvent::error(-13, reason, 0));
                }
            }
            _ => {}
        }
        None
    }

    /// `data` is `{"s": snapshot}`, `{"u": diff}` or `{"c": compressed diff}`.
    fn on_l2(&mut self, data: &Value) -> Option<String> {
        if let Some(snapshot) = data.get("s") {
            let coin = string(snapshot, "coin")?;
            let book = Book::from_snapshot(snapshot)?;
            self.events.push(book.event(self.registry.index_of(coin)));
            self.books.insert(coin.to_string(), book);
            return None;
        }
        let inflated;
        let diff = match data.get("u") {
            Some(diff) => diff,
            None => {
                inflated = inflate_diff(string(data, "c")?)?;
                &inflated
            }
        };
        let coin = string(diff, "c")?;
        // No book: the coin was unsubscribed, or is waiting on a fresh snapshot.
        let book = self.books.get_mut(coin)?;
        if integer(diff, "t").is_some_and(|t| t < book.time) {
            return None;
        }
        if book.apply(diff) {
            self.events.push(book.event(self.registry.index_of(coin)));
            return None;
        }
        self.books.remove(coin);
        Some(coin.to_string())
    }
}

pub async fn run(
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: EventQueue,
    mainnet: bool,
    registry: SharedRegistry,
) {
    // Exact wire payloads currently wanted; replayed on every connect.
    let mut wanted: Vec<Value> = Vec::new();
    let mut feed = Feed {
        events: events.clone(),
        registry,
        seen_trades: TradeDedupe::default(),
        books: HashMap::new(),
    };
    let mut backoff = Backoff::default();
    let mut reconnects: u32 = 0;
    loop {
        match tokio_tungstenite::connect_async(endpoint(mainnet)).await {
            Ok((mut socket, _)) => {
                reconnects = 0;
                backoff.reset();
                events.push(PcEvent::conn(PC_SOCK_MARKET, PC_CONN_CONNECTED, 0, 0));
                feed.books.clear();
                for payload in &wanted {
                    send(&mut socket, "subscribe", payload).await;
                }
                if !serve(&mut socket, &mut commands, &mut wanted, &mut feed).await {
                    return;
                }
            }
            Err(error) => {
                events.push(PcEvent::error(-3, &format!("websocket connect failed: {error}"), 0))
            }
        }
        events.push(PcEvent::conn(PC_SOCK_MARKET, PC_CONN_DISCONNECTED, reconnects, 0));
        reconnects = reconnects.saturating_add(1);
        events.push(PcEvent::conn(PC_SOCK_MARKET, PC_CONN_RECONNECTING, reconnects, 0));
        tokio::time::sleep(Duration::from_millis(backoff.next_ms())).await;
    }
}

/// Drives one connection until it drops (true) or the engine goes away (false). Commands that
/// arrive while disconnected simply wait in the channel and are applied on the next connect.
async fn serve(
    socket: &mut Socket,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    wanted: &mut Vec<Value>,
    feed: &mut Feed,
) -> bool {
    let mut heartbeat = Heartbeat::new(6);
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    let mut last_resync = Instant::now();
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                // A payload already live is skipped: the venue rejects a duplicate subscribe.
                Some(Command::Subscribe(sub)) => {
                    for payload in payloads(&sub) {
                        if !wanted.contains(&payload) {
                            send(socket, "subscribe", &payload).await;
                            wanted.push(payload);
                        }
                    }
                }
                Some(Command::Unsubscribe(sub)) => {
                    for payload in payloads(&sub) {
                        if let Some(at) = wanted.iter().position(|live| *live == payload) {
                            wanted.remove(at);
                            send(socket, "unsubscribe", &payload).await;
                            if payload["type"] == "l2" {
                                feed.books.remove(&sub.coin);
                            }
                        }
                    }
                }
                None => return false,
            },
            _ = ping.tick() => {
                if !heartbeat.ping(socket).await {
                    return true;
                }
            }
            frame = socket.next() => match frame {
                Some(Ok(Message::Text(text))) => {
                    heartbeat.on_message();
                    if let Some(coin) = feed.on_text(&text) {
                        // The book drifted: drop the subscription and take a new snapshot.
                        // Throttled so a persistent fault cannot turn into a request storm.
                        let live = wanted.iter().find(|p| p["type"] == "l2" && p["c"] == coin.as_str());
                        if let (Some(payload), true) = (live, last_resync.elapsed() > Duration::from_secs(2)) {
                            last_resync = Instant::now();
                            send(socket, "unsubscribe", payload).await;
                            send(socket, "subscribe", payload).await;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = socket.send(Message::Pong(payload)).await;
                }
                Some(Ok(Message::Pong(_))) => {
                    if let Some(rtt_us) = heartbeat.on_pong() {
                        feed.events.push(PcEvent::conn(PC_SOCK_MARKET, PC_CONN_CONNECTED, 0, rtt_us));
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return true,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::universe::test_registry;

    fn feed(names: &[&str]) -> Feed {
        Feed {
            events: EventQueue::new(256),
            registry: test_registry(names),
            seen_trades: TradeDedupe::default(),
            books: HashMap::new(),
        }
    }

    fn levels(expected: &Value) -> Vec<(i64, i64)> {
        let scaled = |v: &Value| crate::codec::decimal::scaled(v.as_str().unwrap());
        expected.as_array().unwrap().iter().map(|l| (scaled(&l[0]), scaled(&l[1]))).collect()
    }

    /// A real capture: the venue's snapshot followed by twelve compressed diffs, checked
    /// against the book an independent implementation derived from the same messages.
    #[test]
    fn l2_diffs_rebuild_the_book_the_venue_describes() {
        let path = format!("{}/../tests/fixtures/ws/l2_btc.json", env!("CARGO_MANIFEST_DIR"));
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut feed = feed(&["ETH", "BTC"]);
        let messages = fixture["messages"].as_array().unwrap();
        for message in messages {
            assert_eq!(feed.on_text(&message.to_string()), None);
        }

        let mut last = None;
        let mut emitted = 0;
        while let Some(event) = feed.events.pop() {
            assert_eq!((event.kind, event.asset), (PC_EV_L2_BOOK, 1));
            emitted += 1;
            last = Some(event);
        }
        assert_eq!(emitted, messages.len());
        let last = last.unwrap();
        let l2 = unsafe { last.u.l2 };
        let side = |levels: &[PcLevel], n: u8| -> Vec<(i64, i64)> {
            levels[..n as usize].iter().map(|l| (l.px, l.sz)).collect()
        };
        assert_eq!(last.exch_time_ms, fixture["expected_time"].as_u64().unwrap());
        assert_eq!(side(&l2.bids, l2.n_bid), levels(&fixture["expected_bids"]));
        assert_eq!(side(&l2.asks, l2.n_ask), levels(&fixture["expected_asks"]));
    }

    #[test]
    fn a_diff_that_does_not_fit_asks_for_a_fresh_snapshot() {
        let mut feed = feed(&["BTC"]);
        let snapshot = json!({"channel": "l2", "data": {"s": {"coin": "BTC", "time": 10, "levels": [
            [{"px": "100", "sz": "1", "n": 1}, {"px": "99", "sz": "2", "n": 1}],
            [{"px": "101", "sz": "1", "n": 1}]]}}});
        assert_eq!(feed.on_text(&snapshot.to_string()), None);

        let diff = |t: u64, l: Value, r: Value| {
            json!({"channel": "l2", "data": {"u": {"c": "BTC", "t": t, "l": l, "r": r}}}).to_string()
        };
        // Replace, insert and delete-by-index all in one diff.
        let ok = diff(11, json!([[{"p": "100", "s": "3"}, {"p": "98", "s": "4"}], []]), json!([[1], []]));
        assert_eq!(feed.on_text(&ok), None);
        let bids: Vec<i64> = feed.books["BTC"].sides[0].iter().map(|l| l.px / 100_000_000).collect();
        assert_eq!(bids, [100, 98]);
        // An older diff is ignored; an out-of-range index or a crossed result forces a resync.
        assert_eq!(feed.on_text(&diff(5, json!([[], []]), json!([[9], []]))), None);
        assert_eq!(
            feed.on_text(&diff(12, json!([[], []]), json!([[9], []]))),
            Some("BTC".to_string())
        );
        assert!(feed.books.is_empty());
        assert_eq!(feed.on_text(&ok), None, "diffs are dropped until the next snapshot");

        assert_eq!(feed.on_text(&snapshot.to_string()), None);
        let crossing = diff(13, json!([[{"p": "102", "s": "1"}], []]), json!([[], []]));
        assert_eq!(feed.on_text(&crossing), Some("BTC".to_string()));
    }

    #[test]
    fn trades_take_their_asset_from_each_print_and_replays_are_dropped() {
        let mut feed = feed(&["BTC", "ETH"]);
        let message = json!({"channel": "trades", "data": [
            {"coin": "BTC", "side": "B", "px": "77405.0", "sz": "0.17068", "time": 1787375626227u64, "tid": 1},
            {"coin": "ETH", "side": "A", "px": "2517.7", "sz": "1.5", "time": 1787375626228u64, "tid": 2}]})
        .to_string();
        feed.on_text(&message);
        feed.on_text(&message);
        let assets: Vec<u32> = std::iter::from_fn(|| feed.events.pop()).map(|e| e.asset).collect();
        assert_eq!(assets, [0, 1]);
    }

    #[test]
    fn subscriptions_expand_to_exact_wire_payloads() {
        let sub = Subscription {
            coin: "BTC".into(),
            mask: PC_STREAM_BBO | PC_STREAM_L2 | PC_STREAM_CANDLE,
            interval: 7,
            n_sig_figs: Some(4),
            mantissa: None,
        };
        assert_eq!(
            payloads(&sub),
            [
                json!({"type": "bbo", "coin": "BTC"}),
                json!({"type": "l2", "c": "BTC", "s": 4, "m": null}),
                json!({"type": "candle", "coin": "BTC", "interval": "30m"}),
            ]
        );
        // Sub-minute chart intervals are folded locally and have no venue candle stream.
        assert!(payloads(&Subscription { mask: PC_STREAM_CANDLE, interval: 1, ..sub }).is_empty());
    }
}
