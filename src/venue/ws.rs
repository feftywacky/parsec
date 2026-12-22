use super::wire::{self, AssetCtx, Candle, Clearinghouse, Fill, Level, StatusRow, Trade};
use super::{Backoff, Event, Fetch, Venue};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

pub const MAX_LEVELS: usize = 24;

pub enum Command {
    Sub(Value),
    Unsub(Value),
}

fn endpoint(mainnet: bool) -> &'static str {
    if mainnet { "wss://api.hyperliquid.xyz/ws" } else { "wss://api.hyperliquid-testnet.xyz/ws" }
}

async fn send(socket: &mut Socket, method: &str, subscription: &Value) {
    let request = json!({"method": method, "subscription": subscription});
    let _ = socket.send(Message::Text(request.to_string().into())).await;
}

struct Heartbeat {
    teardown: u32,
    outstanding: u32,
    sent_at: Option<Instant>,
    last_message: Instant,
}

impl Heartbeat {
    fn new(teardown: u32) -> Self {
        Self { teardown, outstanding: 0, sent_at: None, last_message: Instant::now() }
    }

    async fn ping(&mut self, socket: &mut Socket) -> bool {
        if self.outstanding >= self.teardown
            || self.last_message.elapsed() > Duration::from_secs(60)
            || socket.send(Message::Ping(Vec::new().into())).await.is_err()
        {
            return false;
        }
        self.sent_at.get_or_insert_with(Instant::now);
        self.outstanding += 1;
        true
    }

    fn on_pong(&mut self) -> Option<u32> {
        self.last_message = Instant::now();
        self.outstanding = 0;
        Some(self.sent_at.take()?.elapsed().as_micros().min(u32::MAX as u128) as u32)
    }
}

enum Frame {
    Text(String),
    Rtt(u32),
    Closed,
    Other,
}

async fn next_frame(socket: &mut Socket, heartbeat: &mut Heartbeat) -> Frame {
    match socket.next().await {
        Some(Ok(Message::Text(text))) => {
            heartbeat.last_message = Instant::now();
            Frame::Text(text.to_string())
        }
        Some(Ok(Message::Ping(payload))) => {
            let _ = socket.send(Message::Pong(payload)).await;
            Frame::Other
        }
        Some(Ok(Message::Pong(_))) => heartbeat.on_pong().map_or(Frame::Other, Frame::Rtt),
        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => Frame::Closed,
        _ => Frame::Other,
    }
}

fn parse(text: &str, tx: &UnboundedSender<Event>, socket: &str) -> Option<Value> {
    match serde_json::from_str(text) {
        Ok(value) => Some(value),
        Err(_) => {
            if !text.starts_with("Websocket connection") {
                let _ = tx.send(Event::Notice(2, format!("non-JSON frame from the {socket} socket")));
            }
            None
        }
    }
}

#[derive(Default)]
struct Book {
    sides: [Vec<Level>; 2],
    time: u64,
}

fn level(value: &Value, px: &str, sz: &str) -> Level {
    Level { px: wire::scaled(&value[px]), sz: wire::scaled(&value[sz]) }
}

impl Book {
    fn from_snapshot(snapshot: &Value) -> Option<Self> {
        let levels = snapshot.get("levels")?.as_array()?;
        let side = |i: usize| -> Vec<Level> {
            levels.get(i).and_then(Value::as_array).into_iter().flatten().map(|l| level(l, "px", "sz")).collect()
        };
        let book = Self { sides: [side(0), side(1)], time: snapshot["time"].as_u64().unwrap_or(0) };
        book.is_consistent().then_some(book)
    }

    fn apply(&mut self, diff: &Value) -> bool {
        for (i, side) in self.sides.iter_mut().enumerate() {
            let mut removed: Vec<usize> =
                diff["r"][i].as_array().into_iter().flatten().filter_map(|v| v.as_u64().map(|v| v as usize)).collect();
            removed.sort_unstable();
            removed.dedup();
            for &index in removed.iter().rev() {
                if index >= side.len() {
                    return false;
                }
                side.remove(index);
            }
            let key = |px: i64| if i == 0 { -px } else { px };
            for update in diff["l"][i].as_array().into_iter().flatten() {
                let level = level(update, "p", "s");
                match (side.binary_search_by_key(&key(level.px), |l| key(l.px)), level.sz > 0) {
                    (Ok(at), true) => side[at] = level,
                    (Ok(at), false) => drop(side.remove(at)),
                    (Err(at), true) => side.insert(at, level),
                    (Err(_), false) => {}
                }
            }
        }
        self.time = diff["t"].as_u64().unwrap_or(self.time);
        self.is_consistent()
    }

    fn is_consistent(&self) -> bool {
        let ordered = |side: &[Level], ascending: bool| {
            side.iter().all(|l| l.px > 0 && l.sz > 0) && side.windows(2).all(|w| w[0].px != w[1].px && (w[0].px < w[1].px) == ascending)
        };
        let [bids, asks] = &self.sides;
        let crossed = matches!((bids.first(), asks.first()), (Some(b), Some(a)) if b.px >= a.px);
        ordered(bids, false) && ordered(asks, true) && !crossed && bids.len().max(asks.len()) <= 2 * MAX_LEVELS
    }

    fn event(&self, coin: &str) -> Event {
        let side = |i: usize| self.sides[i].iter().take(MAX_LEVELS).copied().collect();
        Event::Book { coin: coin.to_string(), time: self.time, bids: side(0), asks: side(1) }
    }
}

fn inflate(text: &str, limit: usize) -> Option<Value> {
    let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(&B64.decode(text).ok()?, limit).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub struct Feed {
    tx: UnboundedSender<Event>,
    seen: HashSet<u64>,
    seen_order: VecDeque<u64>,
    books: HashMap<String, Book>,
    contexts: Vec<Value>,
}

impl Feed {
    pub fn new(tx: UnboundedSender<Event>) -> Self {
        Self { tx, seen: HashSet::new(), seen_order: VecDeque::new(), books: HashMap::new(), contexts: Vec::new() }
    }

    fn is_new_trade(&mut self, tid: u64) -> bool {
        if tid == 0 {
            return true;
        }
        if !self.seen.insert(tid) {
            return false;
        }
        self.seen_order.push_back(tid);
        if self.seen_order.len() > 256 {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }

    pub fn on_text(&mut self, text: &str) -> Option<String> {
        let message = parse(text, &self.tx, "market")?;
        let data = &message["data"];
        let coin = data["coin"].as_str().unwrap_or("").to_string();
        let event = match message["channel"].as_str().unwrap_or("") {
            "l2" => return self.on_l2(data),
            "pac" => Event::Contexts(self.on_contexts(data)?),
            "bbo" => {
                let side = |i: usize| data["bbo"].get(i).filter(|l| !l.is_null()).map(|l| level(l, "px", "sz"));
                Event::Bbo { coin, time: data["time"].as_u64().unwrap_or(0), bid: side(0), ask: side(1) }
            }
            "trades" => {
                let trades: Vec<Trade> = data
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| Trade {
                        coin: t["coin"].as_str().unwrap_or("").to_string(),
                        px: wire::scaled(&t["px"]),
                        sz: wire::scaled(&t["sz"]),
                        time: t["time"].as_u64().unwrap_or(0),
                        tid: t["tid"].as_u64().unwrap_or(0),
                        buy: t["side"] == "B",
                    })
                    .filter(|t| self.is_new_trade(t.tid))
                    .collect();
                if trades.is_empty() {
                    return None;
                }
                Event::Trades(trades)
            }
            "activeAssetCtx" => Event::Ctx { coin, ctx: serde_json::from_value(data["ctx"].clone()).unwrap_or_default() },
            "candle" => {
                let interval = data["i"].as_str().unwrap_or("").to_string();
                let candle: Candle = serde_json::from_value(data.clone()).ok()?;
                Event::Candles { coin: data["s"].as_str().unwrap_or("").to_string(), interval, candles: vec![candle], snapshot: false }
            }
            "error" => {
                let reason = data.as_str().unwrap_or("unknown market-socket error");
                if reason.starts_with("Already ") {
                    return None;
                }
                Event::Notice(2, reason.to_string())
            }
            _ => return None,
        };
        let _ = self.tx.send(event);
        None
    }

    fn on_contexts(&mut self, data: &Value) -> Option<Vec<AssetCtx>> {
        let dexes = inflate(data.as_str()?, 16 << 20)?;
        let rows = dexes.as_array()?.iter().find(|dex| dex[0] == "")?[1].as_array()?;
        self.contexts.resize(self.contexts.len().max(rows.len()), json!({}));
        for (held, row) in self.contexts.iter_mut().zip(rows) {
            for (key, value) in row.as_object().into_iter().flatten() {
                held[key.as_str()] = value.clone();
            }
        }
        Some(self.contexts.iter().map(|row| serde_json::from_value(row.clone()).unwrap_or_default()).collect())
    }

    fn on_l2(&mut self, data: &Value) -> Option<String> {
        if let Some(snapshot) = data.get("s") {
            let coin = snapshot["coin"].as_str()?;
            let book = Book::from_snapshot(snapshot)?;
            let _ = self.tx.send(book.event(coin));
            self.books.insert(coin.to_string(), book);
            return None;
        }
        let inflated;
        let diff = match data.get("u") {
            Some(diff) => diff,
            None => {
                inflated = inflate(data["c"].as_str()?, 1 << 20)?;
                &inflated
            }
        };
        let coin = diff["c"].as_str()?;
        let book = self.books.get_mut(coin)?;
        if diff["t"].as_u64().is_some_and(|t| t < book.time) {
            return None;
        }
        if book.apply(diff) {
            let _ = self.tx.send(book.event(coin));
            return None;
        }
        self.books.remove(coin);
        Some(coin.to_string())
    }
}

async fn reconnect(tx: &UnboundedSender<Event>, user: bool, backoff: &mut Backoff, reconnects: &mut u32) {
    *reconnects = reconnects.saturating_add(1);
    let _ = tx.send(Event::Conn { user, up: false, rtt_us: 0, reconnects: *reconnects });
    tokio::time::sleep(Duration::from_millis(backoff.next_ms())).await;
}

pub async fn market(mainnet: bool, tx: UnboundedSender<Event>, mut commands: UnboundedReceiver<Command>) {
    let mut wanted: Vec<Value> = Vec::new();
    let mut feed = Feed::new(tx.clone());
    let (mut backoff, mut reconnects) = (Backoff::default(), 0);
    loop {
        match tokio_tungstenite::connect_async(endpoint(mainnet)).await {
            Ok((mut socket, _)) => {
                reconnects = 0;
                backoff.reset();
                let _ = tx.send(Event::Conn { user: false, up: true, rtt_us: 0, reconnects: 0 });
                feed.books.clear();
                feed.contexts.clear();
                for payload in &wanted {
                    send(&mut socket, "subscribe", payload).await;
                }
                if !serve_market(&mut socket, &mut commands, &mut wanted, &mut feed).await {
                    return;
                }
            }
            Err(e) => drop(tx.send(Event::Notice(2, format!("websocket connect failed: {e}")))),
        }
        reconnect(&tx, false, &mut backoff, &mut reconnects).await;
    }
}

async fn serve_market(
    socket: &mut Socket,
    commands: &mut UnboundedReceiver<Command>,
    wanted: &mut Vec<Value>,
    feed: &mut Feed,
) -> bool {
    let mut heartbeat = Heartbeat::new(6);
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    let mut last_resync = Instant::now();
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Sub(payload)) => {
                    if !wanted.contains(&payload) {
                        send(socket, "subscribe", &payload).await;
                        wanted.push(payload);
                    }
                }
                Some(Command::Unsub(payload)) => {
                    if let Some(at) = wanted.iter().position(|live| *live == payload) {
                        wanted.remove(at);
                        send(socket, "unsubscribe", &payload).await;
                        if payload["type"] == "l2" {
                            feed.books.remove(payload["c"].as_str().unwrap_or(""));
                        }
                    }
                }
                None => return false,
            },
            _ = ping.tick() => if !heartbeat.ping(socket).await { return true },
            frame = next_frame(socket, &mut heartbeat) => match frame {
                Frame::Text(text) => {
                    let Some(coin) = feed.on_text(&text) else { continue };
                    let live = wanted.iter().find(|p| p["type"] == "l2" && p["c"] == coin.as_str()).cloned();
                    if let (Some(payload), true) = (live, last_resync.elapsed() > Duration::from_secs(2)) {
                        last_resync = Instant::now();
                        send(socket, "unsubscribe", &payload).await;
                        send(socket, "subscribe", &payload).await;
                    }
                }
                Frame::Rtt(rtt_us) => drop(feed.tx.send(Event::Conn { user: false, up: true, rtt_us, reconnects: 0 })),
                Frame::Closed => return true,
                Frame::Other => {}
            }
        }
    }
}

pub async fn user(venue: Venue, master: String) {
    let tx = venue.tx.clone();
    let (mut backoff, mut reconnects) = (Backoff::default(), 0);
    loop {
        match tokio_tungstenite::connect_async(endpoint(venue.mainnet)).await {
            Ok((mut socket, _)) => {
                reconnects = 0;
                backoff.reset();
                let _ = tx.send(Event::Conn { user: true, up: true, rtt_us: 0, reconnects: 0 });
                for kind in ["orderUpdates", "userFills", "userFundings", "clearinghouseState", "notification"] {
                    send(&mut socket, "subscribe", &json!({"type": kind, "user": master})).await;
                }
                venue.fetch(Fetch::Account(master.clone()));
                let mut heartbeat = Heartbeat::new(3);
                let mut ping = tokio::time::interval(Duration::from_secs(15));
                loop {
                    tokio::select! {
                        _ = ping.tick() => if !heartbeat.ping(&mut socket).await { break },
                        frame = next_frame(&mut socket, &mut heartbeat) => match frame {
                            Frame::Text(text) => {
                                if let Some(message) = parse(&text, &tx, "user") {
                                    on_user_message(&tx, &message);
                                }
                            }
                            Frame::Rtt(rtt_us) => drop(tx.send(Event::Conn { user: true, up: true, rtt_us, reconnects: 0 })),
                            Frame::Closed => break,
                            Frame::Other => {}
                        }
                    }
                }
            }
            Err(e) => drop(tx.send(Event::Notice(2, format!("user websocket connect failed: {e}")))),
        }
        reconnect(&tx, true, &mut backoff, &mut reconnects).await;
    }
}

fn rows(data: &Value, key: &str) -> Vec<Value> {
    data.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

pub fn sorted_fills(rows: Vec<Value>) -> Vec<Fill> {
    let mut fills: Vec<Fill> = rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect();
    fills.sort_by_key(|f| (f.time, f.tid));
    fills
}

fn on_user_message(tx: &UnboundedSender<Event>, message: &Value) {
    let data = &message["data"];
    let event = match message["channel"].as_str().unwrap_or("") {
        "orderUpdates" => Event::OrderUpdates(
            data.as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| serde_json::from_value::<StatusRow>(row.clone()).ok())
                .map(|row| row.into_order(false))
                .collect(),
        ),
        "userFills" => Event::Fills(sorted_fills(rows(data, "fills"))),
        "userFundings" => Event::Funding(wire::funding_rows(&rows(data, "fundings"))),
        "clearinghouseState" => {
            match serde_json::from_value::<Clearinghouse>(data.get("clearinghouseState").unwrap_or(data).clone()) {
                Ok(state) => Event::Account(state),
                Err(e) => Event::Notice(2, format!("clearinghouseState decode failed: {e}")),
            }
        }
        "error" => Event::Notice(2, data.as_str().unwrap_or("unknown user-socket error").to_string()),
        "notification" => match data["notification"].as_str() {
            Some(text) => Event::Notice(0, text.to_string()),
            None => return,
        },
        _ => return,
    };
    let _ = tx.send(event);
}
