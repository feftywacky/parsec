//! Network threading model: one tokio runtime owns every socket and request. Results come back
//! to the UI thread only as `Event`s on an unbounded channel; the UI calls into `Venue`, which
//! never blocks it. Signing happens on the runtime with a `Session` the UI hands over.
pub mod arbitrum;
pub mod keystore;
pub mod sign;
pub mod wire;
pub mod ws;

use k256::ecdsa::SigningKey;
use keystore::{Keystore, SecretKey};
use rand_core::{OsRng, RngCore};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sign::{Session, SignatureWire, SignedAction};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use wire::*;
use zeroize::Zeroizing;

const AGENT_LIFETIME_MS: u64 = 180 * 24 * 60 * 60 * 1000;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn default_keystore_path(mainnet: bool) -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    home.join(".parsec").join(if mainnet { "keystore-mainnet.json" } else { "keystore-testnet.json" })
}

pub enum Event {
    Meta(Vec<AssetInfo>),
    Book { coin: String, time: u64, bids: Vec<Level>, asks: Vec<Level> },
    Bbo { coin: String, time: u64, bid: Option<Level>, ask: Option<Level> },
    Trades(Vec<Trade>),
    Ctx { coin: String, ctx: AssetCtx },
    Contexts(Vec<AssetCtx>),
    Candles { coin: String, interval: String, candles: Vec<Candle>, snapshot: bool },
    Account(Clearinghouse),
    Spot { total: i64, hold: i64 },
    Pooled(bool),
    AssetData { coin: String, data: AssetData },
    Fees(Fees),
    RateBudget(i64),
    RateLimited,
    OpenOrders(Vec<Order>),
    OrderUpdates(Vec<Order>),
    History(Vec<Order>),
    Fills(Vec<Fill>),
    Funding(Vec<Funding>),
    Rejected { coin: String, reason: String },
    LeverageSet(Option<String>),
    Conn { user: bool, up: bool, rtt_us: u32, reconnects: u32 },
    Notice(u8, String),
    Unlocked(Arc<Session>),
    UnlockFailed(String),
    Setup(String),
    SetupFailed(String),
    Transfer(Progress),
    Arbitrum(Option<(i64, u128)>),
}

impl Event {
    pub fn is_account(&self) -> bool {
        use Event::*;
        matches!(
            self,
            Account(_) | Spot { .. } | Pooled(_) | AssetData { .. } | Fees(_) | RateBudget(_) | OpenOrders(_) | OrderUpdates(_) | History(_) | Fills(_) | Funding(_) | Conn { user: true, .. } | Arbitrum(_)
        )
    }
}

pub enum Progress {
    Working(String),
    Done(String),
    Failed(String),
}

fn account_key(text: &str, session: &Session) -> Result<SigningKey, String> {
    let key = sign::parse_key(text).map_err(|e| format!("Could not sign: {e}."))?;
    let owner = sign::address_of(key.verifying_key());
    if owner != session.master() {
        return Err(format!("That key is not for this account. It belongs to {}.", sign::format_address(&owner)));
    }
    Ok(key)
}

pub enum Fetch {
    Meta,
    Candles { coin: String, interval: &'static str, width_ms: u64 },
    Account(String),
    OpenOrders(String),
    Fills(String),
    Funding(String),
    History(String),
    AssetData { user: String, coin: String },
    RateLimit(String),
    Fees(String),
    Spot(String),
    Pooled(String),
}

pub struct Backoff {
    attempt: u32,
    state: u64,
}

impl Default for Backoff {
    fn default() -> Self {
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as u64);
        Self { attempt: 0, state: seed | 1 }
    }
}

impl Backoff {
    pub fn next_ms(&mut self) -> u64 {
        let ceiling = (500u64 << self.attempt.min(6)).min(30_000);
        self.attempt = self.attempt.saturating_add(1);
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        ceiling / 2 + self.state % (ceiling / 2)
    }

    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

#[derive(Clone)]
pub struct Venue {
    pub mainnet: bool,
    handle: tokio::runtime::Handle,
    http: reqwest::Client,
    tx: UnboundedSender<Event>,
    market: UnboundedSender<ws::Command>,
    watcher: Arc<Mutex<Option<tokio::task::AbortHandle>>>,
    epoch: u64,
    live_epoch: Arc<AtomicU64>,
}

impl Venue {
    pub fn start(mainnet: bool) -> (Self, UnboundedReceiver<Event>) {
        let (venue, rx, commands) = Self::build(mainnet);
        venue.handle.spawn(ws::market(mainnet, venue.tx.clone(), commands));
        (venue, rx)
    }

    #[cfg(test)]
    pub fn offline(mainnet: bool) -> Self {
        Self::build(mainnet).0
    }

    fn build(mainnet: bool) -> (Self, UnboundedReceiver<Event>, UnboundedReceiver<ws::Command>) {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let runtime = RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("parsec-net")
                .enable_all()
                .build()
                .expect("the network runtime starts")
        });
        let http = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(4)
            .tcp_keepalive(Duration::from_secs(60))
            .timeout(Duration::from_secs(10))
            .build()
            .expect("the HTTP client builds");
        let (tx, rx) = mpsc::unbounded_channel();
        let (market, commands) = mpsc::unbounded_channel();
        let venue = Self { mainnet, handle: runtime.handle().clone(), http, tx, market, watcher: Arc::default(), epoch: 0, live_epoch: Arc::default() };
        (venue, rx, commands)
    }

    pub fn subscribe(&self, payload: Value) {
        let _ = self.market.send(ws::Command::Sub(payload));
    }

    pub fn unsubscribe(&self, payload: Value) {
        let _ = self.market.send(ws::Command::Unsub(payload));
    }

    pub fn watch_account(&self, master: String) {
        let task = self.handle.spawn(ws::user(self.clone(), master));
        if let Some(old) = self.watcher.lock().unwrap().replace(task.abort_handle()) {
            old.abort();
        }
    }

    pub fn forget_account(&mut self) {
        if let Some(task) = self.watcher.lock().unwrap().take() {
            task.abort();
        }
        self.epoch = self.live_epoch.fetch_add(1, Ordering::Relaxed) + 1;
    }

    fn send_account(&self, event: Event) {
        if self.epoch == self.live_epoch.load(Ordering::Relaxed) {
            self.send(event);
        }
    }

    fn send(&self, event: Event) {
        let _ = self.tx.send(event);
    }

    /// Only a 429 is retried: it means the request never reached matching, so resending the
    /// same signed nonce cannot double-submit. Bodies are never logged: they carry account data.
    async fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        let base = if self.mainnet { "https://api.hyperliquid.xyz" } else { "https://api.hyperliquid-testnet.xyz" };
        let mut backoff = Backoff::default();
        for attempt in 0.. {
            let response =
                self.http.post(format!("{base}{path}")).json(body).send().await.map_err(|e| format!("request failed: {e}"))?;
            let status = response.status();
            if status.as_u16() == 429 {
                let retry_ms = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                    .map_or(1000, |secs| secs.saturating_mul(1000));
                self.send(Event::RateLimited);
                if attempt == 4 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(retry_ms.max(backoff.next_ms()))).await;
                continue;
            }
            if !status.is_success() {
                return Err(format!("venue returned HTTP {}", status.as_u16()));
            }
            return response.json().await.map_err(|_| "malformed response body".to_string());
        }
        Err("rate limited (HTTP 429)".to_string())
    }

    async fn info<T: DeserializeOwned>(&self, body: Value) -> Result<T, String> {
        let name = body["type"].as_str().unwrap_or("info").to_string();
        let value = self.post("/info", &body).await.map_err(|e| format!("{name} fetch failed: {e}"))?;
        serde_json::from_value(value).map_err(|e| format!("{name} decode failed: {e}"))
    }

    pub fn fetch(&self, what: Fetch) {
        let venue = self.clone();
        let public = matches!(what, Fetch::Meta | Fetch::Candles { .. });
        self.handle.spawn(async move {
            let event = match venue.run_fetch(what).await {
                Ok(event) => event,
                Err(e) => Event::Notice(2, e),
            };
            if public { venue.send(event) } else { venue.send_account(event) }
        });
    }

    async fn run_fetch(&self, what: Fetch) -> Result<Event, String> {
        Ok(match what {
            Fetch::Meta => Event::Meta(self.info::<Meta>(json!({"type": "meta", "dex": ""})).await?.universe),
            Fetch::Candles { coin, interval, width_ms } => {
                let end = now_ms();
                let req = json!({"coin": coin, "interval": interval, "startTime": end.saturating_sub(width_ms * 5000), "endTime": end});
                let candles = self.info(json!({"type": "candleSnapshot", "req": req})).await?;
                Event::Candles { coin, interval: interval.to_string(), candles, snapshot: true }
            }
            Fetch::Account(user) => Event::Account(self.info(json!({"type": "clearinghouseState", "user": user})).await?),
            Fetch::OpenOrders(user) => Event::OpenOrders(self.info(json!({"type": "frontendOpenOrders", "user": user})).await?),
            Fetch::Fills(user) => {
                Event::Fills(ws::sorted_fills(self.info(json!({"type": "userFills", "user": user, "aggregateByTime": false})).await?))
            }
            Fetch::Funding(user) => self.fetch_funding(&user).await?,
            Fetch::History(user) => {
                let mut rows: Vec<StatusRow> = self.info(json!({"type": "historicalOrders", "user": user})).await?;
                rows.sort_by_key(|row| row.status_timestamp);
                Event::History(rows.into_iter().map(|row| row.into_order(true)).collect())
            }
            Fetch::AssetData { user, coin } => {
                let data = self.info(json!({"type": "activeAssetData", "user": user, "coin": coin})).await?;
                Event::AssetData { coin, data }
            }
            Fetch::RateLimit(user) => {
                Event::RateBudget(self.info::<RateLimit>(json!({"type": "userRateLimit", "user": user})).await?.remaining())
            }
            Fetch::Fees(user) => Event::Fees(self.info(json!({"type": "userFees", "user": user})).await?),
            Fetch::Spot(user) => {
                let state: SpotState = self.info(json!({"type": "spotClearinghouseState", "user": user})).await?;
                let usdc = state.balances.iter().find(|b| b.coin == "USDC");
                Event::Spot { total: usdc.map_or(0, |b| b.total), hold: usdc.map_or(0, |b| b.hold) }
            }
            Fetch::Pooled(user) => {
                let mode: String = self.info(json!({"type": "userAbstraction", "user": user})).await?;
                Event::Pooled(matches!(mode.as_str(), "unifiedAccount" | "portfolioMargin"))
            }
        })
    }

    async fn fetch_funding(&self, user: &str) -> Result<Event, String> {
        let end = now_ms();
        let mut start = end.saturating_sub(30 * 24 * 60 * 60 * 1000);
        for _ in 0..12 {
            let page: Vec<Value> =
                self.info(json!({"type": "userFunding", "user": user, "startTime": start, "endTime": end})).await?;
            let rows = Event::Funding(wire::funding_rows(&page));
            let Some(last) = page.last().filter(|_| page.len() >= 500).and_then(|row| row["time"].as_u64()) else { return Ok(rows) };
            self.send_account(rows);
            start = if last > start { last } else { last + 1 };
        }
        Ok(Event::Funding(Vec::new()))
    }

    async fn exchange<A: Serialize>(&self, session: &Session, action: A) -> Result<Value, String> {
        let body = serde_json::to_value(session.sign(action, now_ms())).map_err(|e| format!("could not encode the action: {e}"))?;
        self.post("/exchange", &body).await
    }

    fn spawn_action<F: Future<Output = Result<(), String>> + Send + 'static>(&self, action: F) {
        let tx = self.tx.clone();
        self.handle.spawn(async move {
            if let Err(e) = action.await {
                let _ = tx.send(Event::Notice(2, e));
            }
        });
    }

    async fn report(&self, session: &Session, coins: Vec<String>, action: impl Serialize) -> Result<(), String> {
        let response = self.exchange(session, action).await?;
        let n = coins.len();
        for (coin, reason) in coins.into_iter().zip(wire::errors(&response, n)) {
            if let Some(reason) = reason {
                self.send(Event::Rejected { coin, reason });
            }
        }
        Ok(())
    }

    pub fn place(&self, session: Arc<Session>, coins: Vec<String>, orders: Vec<OrderWire>, grouping: &'static str) {
        let venue = self.clone();
        self.spawn_action(async move { venue.report(&session, coins, OrderAction { typ: "order", orders, grouping }).await });
    }

    pub fn cancel(&self, session: Arc<Session>, targets: Vec<(String, u32, u64)>) {
        let venue = self.clone();
        self.spawn_action(async move { venue.cancel_targets(&session, targets).await });
    }

    async fn cancel_targets(&self, session: &Session, targets: Vec<(String, u32, u64)>) -> Result<(), String> {
        let (coins, cancels) = targets.into_iter().map(|(coin, a, o)| (coin, Cancel { a, o })).unzip();
        self.report(session, coins, CancelAction { typ: "cancel", cancels }).await
    }

    pub fn cancel_all(&self, session: Arc<Session>, perps: Vec<String>) {
        let venue = self.clone();
        self.spawn_action(async move {
            if perps.is_empty() {
                return Err("cancel all: the market list has not loaded yet".to_string());
            }
            let open: Vec<Value> = venue.info(json!({"type": "openOrders", "user": session.master_address()})).await?;
            let targets: Vec<(String, u32, u64)> = open
                .iter()
                .filter_map(|order| {
                    let coin = order["coin"].as_str()?;
                    let asset = perps.iter().position(|name| name == coin)?;
                    Some((coin.to_string(), asset as u32, order["oid"].as_u64()?))
                })
                .collect();
            let skipped = open.len() - targets.len();
            if skipped > 0 {
                venue.send(Event::Notice(1, format!("cancel all: {skipped} order(s) on spot or builder markets were left open")));
            }
            if targets.is_empty() {
                return Ok(());
            }
            venue.cancel_targets(&session, targets).await
        });
    }

    pub fn set_leverage(&self, session: Arc<Session>, asset: u32, is_cross: bool, leverage: u32) {
        let venue = self.clone();
        self.handle.spawn(async move {
            let refusal = match venue.exchange(&session, LeverageAction { typ: "updateLeverage", asset, is_cross, leverage }).await {
                Ok(response) => wire::refusal(&response).map(str::to_string),
                Err(e) => Some(e),
            };
            venue.send(Event::LeverageSet(refusal));
        });
    }

    pub fn unlock(&self, path: PathBuf, passphrase: Zeroizing<String>) {
        let (tx, mainnet) = (self.tx.clone(), self.mainnet);
        self.handle.spawn_blocking(move || {
            let event = match keystore::unlock(mainnet, &path, &passphrase, now_ms()) {
                Ok(session) => Event::Unlocked(Arc::new(session)),
                Err(e) => Event::UnlockFailed(e),
            };
            let _ = tx.send(event);
        });
    }

    /// The account's own key signs one `approveAgent` here and is dropped; only the new agent key
    /// is stored, and it can trade but never withdraw.
    pub fn connect(&self, path: PathBuf, master_key: Zeroizing<String>, passphrase: Zeroizing<String>) {
        let venue = self.clone();
        self.handle.spawn(async move {
            let event = match venue.run_connect(&path, master_key, passphrase).await {
                Ok(session) => Event::Unlocked(Arc::new(session)),
                Err(e) => Event::SetupFailed(e),
            };
            venue.send(event);
        });
    }

    async fn run_connect(&self, path: &Path, master_key: Zeroizing<String>, passphrase: Zeroizing<String>) -> Result<Session, String> {
        self.send(Event::Setup("Generating agent wallet...".into()));
        if path.exists() {
            return Err(format!("{} already exists; reset the account before connecting again", path.display()));
        }
        let (agent_key, agent_address) = sign::new_agent();
        let mut id = [0u8; 4];
        OsRng.fill_bytes(&mut id);
        let nonce = now_ms();
        let agent_name = format!("parsec-{}", hex::encode(id));
        let valid_until = nonce + AGENT_LIFETIME_MS;
        let signed_name = format!("{agent_name} valid_until {valid_until}");
        let (chain, chain_id) = if self.mainnet { ("Mainnet", 0xa4b1) } else { ("Testnet", 0x66eee) };
        let digest = sign::approve_agent_digest(chain_id, chain, &agent_address, &signed_name, nonce);
        let signature = {
            let key = sign::parse_key(&master_key).map_err(|e| format!("Could not sign the approval: {e}"))?;
            sign::sign_digest(&key, &digest)
        };
        drop(master_key);
        let master = sign::recover_address(&digest, &signature).ok_or("Could not sign the approval: it did not verify")?;

        self.send(Event::Setup("Approving the agent wallet at the venue...".into()));
        let action = ApproveAgentAction {
            typ: "approveAgent",
            hyperliquid_chain: chain,
            signature_chain_id: format!("0x{chain_id:x}"),
            agent_address: sign::format_address(&agent_address),
            agent_name: signed_name,
            nonce,
        };
        let body = SignedAction { action, nonce, signature: SignatureWire::new(&signature), vault_address: None };
        let body = serde_json::to_value(&body).map_err(|e| e.to_string())?;
        let response = self.post("/exchange", &body).await.map_err(|e| format!("The venue rejected the approval: {e}"))?;
        if response["status"] != "ok" {
            let reason = response["response"].as_str().map_or_else(|| response.to_string(), str::to_owned);
            return Err(format!("The venue rejected the approval: {reason}"));
        }

        self.send(Event::Setup("Encrypting the keystore...".into()));
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&agent_key.to_bytes());
        let network = if self.mainnet { "mainnet" } else { "testnet" };
        let (master_text, agent_text) = (sign::format_address(&master), sign::format_address(&agent_address));
        let sealed_key = key.clone();
        let keystore = tokio::task::spawn_blocking(move || {
            Keystore::seal(network, master_text, agent_text, agent_name, valid_until, now_ms(), &sealed_key, &passphrase)
        })
        .await
        .map_err(|_| "Approved, but the encryption task failed".to_string())?
        .map_err(|e| format!("Approved, but could not encrypt the keystore: {e}"))?;
        keystore.write(path).map_err(|e| format!("Approved, but could not write {}: {e}", path.display()))?;
        Ok(Session::new(self.mainnet, master, SecretKey::new(*key)))
    }
    pub fn arbitrum_balances(&self, owner: [u8; 20]) {
        let venue = self.clone();
        self.handle.spawn(async move { venue.read_arbitrum(&owner).await });
    }

    async fn read_arbitrum(&self, owner: &[u8; 20]) {
        let chain = if self.mainnet { &arbitrum::MAINNET } else { &arbitrum::TESTNET };
        let mut last = String::new();
        for _ in 0..3 {
            match arbitrum::balances(&self.http, chain, owner).await {
                Ok((usdc, wei)) => return self.send_account(Event::Arbitrum(Some((usdc as i64 * 100, wei)))),
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        self.send_account(Event::Arbitrum(None));
        self.send(Event::Notice(1, format!("Could not read your Arbitrum balance: {last}")));
    }

    pub fn withdraw(&self, session: Arc<Session>, key: Zeroizing<String>, amount: i64) {
        let venue = self.clone();
        self.handle.spawn(async move {
            let progress = match venue.run_withdraw(&session, key, amount).await {
                Ok(text) => Progress::Done(text),
                Err(e) => Progress::Failed(e),
            };
            venue.send(Event::Transfer(progress));
        });
    }

    async fn run_withdraw(&self, session: &Session, key: Zeroizing<String>, amount: i64) -> Result<String, String> {
        let (chain, chain_id) = if self.mainnet { ("Mainnet", 0xa4b1) } else { ("Testnet", 0x66eee) };
        let (destination, amount_text, time) = (session.master_address(), crate::num::wire(amount), now_ms());
        let digest = sign::withdraw_digest(chain_id, chain, &destination, &amount_text, time);
        let signature = sign::sign_digest(&account_key(&key, session)?, &digest);
        drop(key);
        let action = WithdrawAction {
            typ: "withdraw3",
            hyperliquid_chain: chain,
            signature_chain_id: format!("0x{chain_id:x}"),
            destination,
            amount: amount_text.clone(),
            time,
        };
        let body = SignedAction { action, nonce: time, signature: SignatureWire::new(&signature), vault_address: None };
        let body = serde_json::to_value(&body).map_err(|e| e.to_string())?;
        let response = self
            .post("/exchange", &body)
            .await
            .map_err(|e| format!("Hyperliquid did not confirm the withdrawal ({e}). It may still have gone through, so check your balance before trying again."))?;
        if response["status"] != "ok" {
            let reason = response["response"].as_str().map_or_else(|| response.to_string(), str::to_owned);
            return Err(format!("Hyperliquid refused the withdrawal: {reason}"));
        }
        Ok(format!("Withdrawal of {amount_text} USDC submitted. It reaches your Arbitrum wallet in about 5 minutes."))
    }

    pub fn deposit(&self, session: Arc<Session>, key: Zeroizing<String>, amount: i64) {
        let venue = self.clone();
        self.handle.spawn(async move {
            let progress = match venue.run_deposit(&session, key, amount).await {
                Ok(text) => Progress::Done(text),
                Err(e) => Progress::Failed(e),
            };
            venue.send(Event::Transfer(progress));
            venue.read_arbitrum(&session.master()).await;
        });
    }

    async fn run_deposit(&self, session: &Session, key: Zeroizing<String>, amount: i64) -> Result<String, String> {
        let signing = account_key(&key, session)?;
        drop(key);
        let units = u64::try_from(amount / 100).map_err(|_| "The amount must be positive.")?;
        let chain = if self.mainnet { &arbitrum::MAINNET } else { &arbitrum::TESTNET };
        let report = |text: &str| self.send(Event::Transfer(Progress::Working(text.into())));
        let hash = arbitrum::deposit(&self.http, chain, signing, session.master(), units, report).await?;
        Ok(format!(
            "Deposit of {} USDC confirmed on Arbitrum ({}). It reaches your Hyperliquid balance shortly, less Circle's fee.",
            arbitrum::usdc_text(units),
            &hash[..10]
        ))
    }

}
