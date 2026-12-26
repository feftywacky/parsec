use crate::num::{SCALE, mul_div, notional};
use crate::venue::sign::Session;
use crate::venue::wire::*;
use crate::venue::{Event, Fetch, Progress, Venue, keystore, now_ms};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

pub const INTERVALS: [(&str, u64); 12] = [
    ("1s", 1_000),
    ("5s", 5_000),
    ("10s", 10_000),
    ("30s", 30_000),
    ("1m", 60_000),
    ("5m", 300_000),
    ("15m", 900_000),
    ("30m", 1_800_000),
    ("1h", 3_600_000),
    ("4h", 14_400_000),
    ("1d", 86_400_000),
    ("1w", 604_800_000),
];
pub const FIRST_VENUE: usize = 4;
pub const ONE_MINUTE: usize = 4;
pub const AGGREGATIONS: [(i8, u8); 7] = [(-1, 0), (5, 0), (5, 2), (5, 5), (4, 0), (3, 0), (2, 0)];
const CANDLE_CAP: usize = 5000;
pub const FILL_CAP: usize = 2000;
const FUNDING_CAP: usize = 2000;
const HISTORY_CAP: usize = 512;
const NOTICE_CAP: usize = 64;

#[derive(Clone, Copy, Default)]
pub struct FeedClock {
    last: Option<Instant>,
    pub cadence_ms: u64,
}

impl FeedClock {
    fn tick(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last {
            let gap = now.duration_since(last).as_millis() as u64;
            self.cadence_ms = if self.cadence_ms == 0 { gap } else { (self.cadence_ms * 7 + gap) / 8 };
        }
        self.last = Some(now);
    }

    pub fn age_ms(&self) -> Option<u64> {
        self.last.map(|last| last.elapsed().as_millis() as u64)
    }

    pub fn quiet(&self) -> bool {
        self.age_ms().is_some_and(|age| age > 5_000u64.max(self.cadence_ms * 10))
    }
}

#[derive(Default)]
pub struct Market {
    pub bids: Vec<Level>,
    pub asks: Vec<Level>,
    pub book_time: u64,
    pub bid: Option<Level>,
    pub ask: Option<Level>,
    pub bbo_time: u64,
    pub ctx: AssetCtx,
    pub trades: VecDeque<Trade>,
    pub candles: [Vec<Candle>; INTERVALS.len()],
    pub book_clock: FeedClock,
    pub bbo_clock: FeedClock,
    pub ctx_clock: FeedClock,
}

impl Market {
    pub fn touch(&self, is_buy: bool) -> i64 {
        let level = if is_buy { self.ask } else { self.bid };
        level.map_or(0, |l| l.px)
    }

    pub fn mid(&self) -> i64 {
        match (self.bid, self.ask) {
            (Some(b), Some(a)) => b.px + (a.px - b.px) / 2,
            _ => 0,
        }
    }

    pub fn display_book(&self) -> (Vec<Level>, Vec<Level>) {
        let fresh = self.bbo_time >= self.book_time;
        let (bid, ask) = (self.bid.filter(|_| fresh), self.ask.filter(|_| fresh));
        let step = [&self.bids, &self.asks]
            .iter()
            .flat_map(|side| side.windows(2).map(|w| (w[1].px - w[0].px).abs()))
            .filter(|gap| *gap > 0)
            .min()
            .unwrap_or(0);
        let mut bids = merge_side(true, &self.bids, bid, step);
        let mut asks = merge_side(false, &self.asks, ask, step);
        if let (Some(b), Some(a)) = (bids.first().copied(), asks.first().copied()) {
            if b.px >= a.px {
                if bid.is_some() {
                    asks.retain(|l| l.px > b.px);
                } else {
                    bids.retain(|l| l.px < a.px);
                }
            }
        }
        (bids, asks)
    }

    fn reset_book(&mut self) {
        self.bids.clear();
        self.asks.clear();
        self.book_time = 0;
        self.book_clock = FeedClock::default();
    }
}

fn merge_side(is_bid: bool, levels: &[Level], touch: Option<Level>, step: i64) -> Vec<Level> {
    let better = |px: i64, than: i64| if is_bid { px > than } else { px < than };
    let mut out: Vec<Level> = Vec::with_capacity(levels.len() + 1);
    let mut touch_px = 0;
    if let Some(t) = touch.filter(|t| t.sz > 0) {
        touch_px = match levels.first() {
            Some(first) if step > 0 => {
                let (mut k, rem) = ((t.px - first.px) / step, (t.px - first.px) % step);
                if is_bid && rem < 0 {
                    k -= 1;
                } else if !is_bid && rem > 0 {
                    k += 1;
                }
                first.px + k * step
            }
            _ => t.px,
        };
        if !levels.iter().any(|l| l.px == touch_px) || touch_px == t.px {
            out.push(Level { px: touch_px, sz: t.sz });
        }
    }
    for level in levels {
        if out.len() >= crate::venue::ws::MAX_LEVELS {
            break;
        }
        let traded_through = touch_px != 0 && better(level.px, touch_px);
        let deeper = out.last().is_none_or(|last| better(last.px, level.px));
        if level.sz > 0 && !traded_through && deeper {
            out.push(*level);
        }
    }
    out
}

pub struct Sweep {
    pub avg_px: i64,
    pub filled: i64,
    pub unfilled: i64,
    pub slippage_bps: i64,
}

pub fn sweep(levels: &[Level], is_buy: bool, requested: i64, limit: i64, reference: i64) -> Sweep {
    let (mut cost, mut filled) = (0i128, 0i64);
    for level in levels {
        if filled >= requested || (limit > 0 && if is_buy { level.px > limit } else { level.px < limit }) {
            break;
        }
        let take = (requested - filled).min(level.sz);
        cost += level.px as i128 * take as i128;
        filled += take;
    }
    let avg_px = if filled > 0 { (cost / filled as i128) as i64 } else { 0 };
    let slippage_bps = if filled > 0 && reference > 0 {
        let diff = if is_buy { avg_px - reference } else { reference - avg_px };
        (diff as i128 * 10_000 / reference as i128) as i64
    } else {
        0
    };
    Sweep { avg_px, filled, unfilled: requested - filled, slippage_bps }
}

fn apply_candle(series: &mut Vec<Candle>, candle: Candle) {
    match series.last() {
        None => series.push(candle),
        Some(last) if candle.open_ms > last.open_ms => {
            if series.len() == CANDLE_CAP {
                series.remove(0);
            }
            series.push(candle);
        }
        _ => {
            let len = series.len();
            if let Some(slot) = series[len.saturating_sub(4)..].iter_mut().find(|c| c.open_ms == candle.open_ms) {
                *slot = candle;
            }
        }
    }
}

fn backfill(series: &mut Vec<Candle>, items: &[Candle]) {
    if items.is_empty() {
        return;
    }
    let (mut i, mut j) = (series.len(), items.len());
    let mut merged = Vec::with_capacity((i + j).min(CANDLE_CAP));
    while merged.len() < CANDLE_CAP && (i > 0 || j > 0) {
        let take_cached = if i > 0 && j > 0 {
            let (cached, fresh) = (series[i - 1], items[j - 1]);
            if cached.open_ms == fresh.open_ms {
                let take = cached.n >= fresh.n;
                if take { j -= 1 } else { i -= 1 }
                take
            } else {
                cached.open_ms > fresh.open_ms
            }
        } else {
            j == 0
        };
        merged.push(if take_cached {
            i -= 1;
            series[i]
        } else {
            j -= 1;
            items[j]
        });
    }
    merged.reverse();
    *series = merged;
}

fn fold_trade(series: &mut Vec<Candle>, trade: &Trade, width: u64) {
    let open_ms = trade.time - trade.time % width;
    match series.last_mut() {
        Some(bar) if open_ms < bar.open_ms => {}
        Some(bar) if bar.open_ms == open_ms => {
            bar.c = trade.px;
            bar.h = bar.h.max(trade.px);
            bar.l = bar.l.min(trade.px);
            bar.v += trade.sz;
            bar.n += 1;
        }
        _ => {
            let (px, sz) = (trade.px, trade.sz);
            apply_candle(series, Candle { open_ms, o: px, h: px, l: px, c: px, v: sz, n: 1 });
        }
    }
}

pub fn initial_margin(value: i64, leverage: u32) -> i64 {
    if value <= 0 || leverage == 0 { 0 } else { value / leverage as i64 }
}

pub fn fee_estimate(value: i64, rate: i64) -> i64 {
    mul_div(value, rate, SCALE)
}

pub fn qty_from_notional(value: i64, px: i64) -> i64 {
    if value <= 0 || px <= 0 { 0 } else { mul_div(value, SCALE, px) }
}

impl AssetData {
    pub fn available(&self, is_buy: bool) -> i64 {
        self.available_to_trade[!is_buy as usize].max(0)
    }

    pub fn largest_order(&self, is_buy: bool, leverage: u32, rests_at: Option<i64>) -> i64 {
        let affordable = |px: i64| if px > 0 { mul_div(self.available(is_buy), leverage as i64 * SCALE, px) } else { 0 };
        let max = if leverage == self.leverage.value { self.max_trade_szs[!is_buy as usize] } else { affordable(self.mark_px) };
        rests_at.filter(|px| *px > self.mark_px).map_or(max, |px| max.min(affordable(px)))
    }
}

pub fn leaving_room_for_fee(size: i64, leverage: u32, fee_rate: i64) -> i64 {
    mul_div(size, SCALE, SCALE + leverage as i64 * fee_rate.max(0))
}

pub fn maintenance_rate(max_leverage: u32) -> i64 {
    if max_leverage == 0 { 0 } else { SCALE / (2 * max_leverage as i64) }
}

pub fn maintenance_margin(value: i64, rate: i64) -> i64 {
    mul_div(value.abs(), rate, SCALE)
}

pub fn roe_from_price_move(pct: i64, leverage: u32) -> i64 {
    if leverage == 0 { pct } else { pct.saturating_mul(leverage as i64) }
}

pub fn stop_beyond_liquidation(stop: i64, liquidation: i64, signed_size: i64) -> bool {
    if stop <= 0 || liquidation <= 0 || signed_size == 0 {
        return false;
    }
    if signed_size > 0 { stop <= liquidation } else { stop >= liquidation }
}

pub fn estimated_liquidation(entry: i64, signed_size: i64, margin_available: i64, rate: i64) -> i64 {
    if entry <= 0 || signed_size == 0 || margin_available < 0 || !(0..SCALE).contains(&rate) {
        return 0;
    }
    let side: i128 = if signed_size > 0 { 1 } else { -1 };
    let denominator = SCALE as i128 - side * rate as i128;
    if denominator <= 0 {
        return 0;
    }
    let size = (signed_size as i128).abs();
    let scale = SCALE as i128;
    let movement = margin_available as i128 * scale * scale / (size * denominator);
    let result = entry as i128 - side * movement;
    if result <= 0 || result > i64::MAX as i128 { 0 } else { result as i64 }
}

fn kept(p: &Position, resulting: i64) -> i64 {
    if (p.szi > 0) == (resulting > 0) { p.szi.abs().min(resulting.abs()) } else { 0 }
}

pub fn order_margin(position: Option<&Position>, signed_order: i64, mark: i64, leverage: u32, cross: bool) -> i64 {
    let existing = position.map_or(0, |p| p.szi);
    let opposes = existing != 0 && (existing > 0) != (signed_order > 0);
    if !opposes {
        return initial_margin(notional(mark, signed_order.abs()), leverage);
    }
    if signed_order.abs() <= existing.abs() {
        return 0;
    }
    let released = position.filter(|p| p.leverage.is_cross() == cross).map_or(0, |p| p.margin_used);
    (initial_margin(notional(mark, (existing + signed_order).abs()), leverage) - released).max(0)
}

pub fn cross_liquidation(position: Option<&Position>, account_value: i64, maintenance_used: i64, entry: i64, resulting: i64, rate: i64) -> i64 {
    let (mut equity, mut others) = (account_value, maintenance_used);
    if let Some(p) = position.filter(|p| p.leverage.is_cross() && p.szi != 0) {
        equity -= mul_div(p.unrealized_pnl, kept(p, resulting), p.szi.abs());
        others = (others - maintenance_margin(p.position_value, rate)).max(0);
    }
    estimated_liquidation(entry, resulting, equity - others - maintenance_margin(notional(entry, resulting.abs()), rate), rate)
}

pub fn isolated_liquidation(position: Option<&Position>, order_margin: i64, entry: i64, resulting: i64, leverage: u32, rate: i64) -> i64 {
    let value = notional(entry, resulting.abs());
    let posted = match position.filter(|p| !p.leverage.is_cross() && kept(p, resulting) > 0) {
        Some(p) => mul_div(p.margin_used - p.unrealized_pnl, kept(p, resulting), p.szi.abs()) + order_margin,
        None => initial_margin(value, leverage),
    };
    estimated_liquidation(entry, resulting, posted - maintenance_margin(value, rate), rate)
}

pub fn blended_entry(old_entry: i64, old_size: i64, new_entry: i64, new_size: i64) -> i64 {
    let (a, b) = ((old_size as i128).abs(), (new_size as i128).abs());
    if a + b <= 0 {
        return new_entry;
    }
    ((old_entry as i128 * a + new_entry as i128 * b) / (a + b)) as i64
}

pub fn cost_basis(p: &Position) -> i64 {
    initial_margin(notional(p.entry_px, p.szi.abs()), p.leverage.value)
}

pub fn roe_bps(pnl: i64, p: &Position) -> i64 {
    let base = cost_basis(p);
    if base > 0 { (pnl as i128 * 10_000 / base as i128) as i64 } else { 0 }
}

#[derive(Default)]
pub struct Realized {
    pub pnl: i64,
    pub fees: i64,
    pub fills: u32,
    pub complete: bool,
}

pub fn realized_since_open<'a>(szi: i64, fills: impl Iterator<Item = &'a Fill>) -> Realized {
    let mut out = Realized { complete: szi == 0, ..Realized::default() };
    if szi == 0 {
        return out;
    }
    let mut size = szi;
    for f in fills.filter(|f| f.sz > 0) {
        let before = size - if f.side == "B" { f.sz } else { -f.sz };
        out.fills += 1;
        if before != 0 && (before > 0) != (size > 0) {
            let fee = mul_div(f.fee, size.abs(), f.sz);
            out.pnl -= fee;
            out.fees += fee;
            out.complete = true;
            return out;
        }
        out.pnl += f.closed_pnl - f.fee;
        out.fees += f.fee;
        if before == 0 {
            out.complete = true;
            return out;
        }
        size = before;
    }
    out
}

#[derive(Clone, Copy, Default)]
pub struct Marks {
    pub account_value: i64,
    pub cross_account_value: i64,
    pub total_margin_used: i64,
    pub total_ntl_pos: i64,
    pub withdrawable: i64,
    pub cross_maintenance: i64,
}

fn apply_live_mark(m: &mut Marks, p: &Position, live_mark: i64, rate: i64) {
    let size = p.szi.abs();
    if live_mark <= 0 || size <= 0 || p.position_value == 0 || p.leverage.value == 0 {
        return;
    }
    let snap = p.position_value.abs();
    let live = notional(live_mark, size);
    let d_value = live - snap;
    let d_unrealized = if p.szi > 0 { d_value } else { -d_value };
    m.account_value += d_unrealized;
    m.total_ntl_pos += d_value;
    if !p.leverage.is_cross() {
        m.total_margin_used += d_unrealized;
        return;
    }
    let d_margin = initial_margin(live, p.leverage.value) - initial_margin(snap, p.leverage.value);
    m.cross_account_value += d_unrealized;
    m.total_margin_used += d_margin;
    m.withdrawable += d_unrealized - d_margin;
    if rate > 0 {
        m.cross_maintenance += maintenance_margin(live, rate) - maintenance_margin(snap, rate);
    }
}

#[derive(Clone, Copy, Default)]
pub struct Conn {
    pub seen: bool,
    pub up: bool,
    pub rtt_us: u32,
    pub reconnects: u32,
}

#[derive(Clone, PartialEq)]
pub enum Auth {
    NoKeystore,
    Locked,
    Unlocking,
    Unlocked,
    Failed(String),
    Expired,
}

pub struct Notice {
    pub level: u8,
    pub text: String,
}

pub enum Setup {
    Idle,
    Working(String),
    Failed(String),
}

pub struct Model {
    pub venue: Venue,
    pub mainnet: bool,
    pub keystore: PathBuf,
    pub keystore_header: Option<keystore::Keystore>,
    pub universe: Vec<AssetInfo>,
    index: HashMap<String, usize>,
    pub coin: String,
    pub start_coin: Option<String>,
    charts: Vec<(String, usize)>,
    candle_subs: BTreeSet<(String, usize)>,
    pub subs: Vec<Value>,
    pub aggregation: usize,
    pub markets: HashMap<String, Market>,
    contexts: Vec<AssetCtx>,
    pub session: Option<Arc<Session>>,
    signed_out: bool,
    unlocking: bool,
    unlock_error: Option<String>,
    pub setup: Setup,
    pub transfer: Option<Progress>,
    pub arbitrum: Option<Option<(i64, u128)>>,
    pub pooled: Option<bool>,
    pub account: Option<Clearinghouse>,
    account_time: u64,
    pub spot: Option<(i64, i64)>,
    pub asset_data: Option<(String, AssetData)>,
    pub fees: Option<Fees>,
    pub rate_budget: Option<i64>,
    pub open_orders: Vec<Order>,
    live: VecDeque<(Instant, bool, Order)>,
    pub history: VecDeque<Order>,
    pub fills: Vec<Fill>,
    fill_ids: HashSet<u64>,
    pub funding: Vec<Funding>,
    funding_keys: HashSet<(String, u64)>,
    pub notices: VecDeque<Notice>,
    pub notices_pushed: u64,
    pub margin_refusal: (u64, String),
    pub conn: [Conn; 2],
    history_fetched: bool,
    last_meta_fetch: u64,
    last_account_poll: u64,
    last_slow_poll: u64,
    last_rate_notice: u64,
}

trait HasCoin {
    fn coin(&self) -> &str;
}

impl HasCoin for Order {
    fn coin(&self) -> &str {
        &self.coin
    }
}

impl HasCoin for Fill {
    fn coin(&self) -> &str {
        &self.coin
    }
}

impl HasCoin for Funding {
    fn coin(&self) -> &str {
        &self.coin
    }
}

fn time_insert<T>(rows: &mut Vec<T>, row: T, cap: usize, time: impl Fn(&T) -> u64) -> bool {
    let at = rows.partition_point(|r| time(r) <= time(&row));
    if rows.len() == cap {
        if at == 0 {
            return false;
        }
        rows.remove(0);
        rows.insert(at - 1, row);
    } else {
        rows.insert(at, row);
    }
    true
}

impl Model {
    pub fn new(venue: Venue, keystore: PathBuf) -> Self {
        Self {
            mainnet: venue.mainnet,
            keystore_header: keystore::Keystore::read(&keystore),
            keystore,
            venue,
            universe: Vec::new(),
            index: HashMap::new(),
            coin: String::new(),
            start_coin: None,
            charts: Vec::new(),
            candle_subs: BTreeSet::new(),
            subs: Vec::new(),
            aggregation: 0,
            markets: HashMap::new(),
            contexts: Vec::new(),
            session: None,
            signed_out: false,
            unlocking: false,
            unlock_error: None,
            setup: Setup::Idle,
            transfer: None,
            arbitrum: None,
            pooled: None,
            account: None,
            account_time: 0,
            spot: None,
            asset_data: None,
            fees: None,
            rate_budget: None,
            open_orders: Vec::new(),
            live: VecDeque::new(),
            history: VecDeque::new(),
            fills: Vec::new(),
            fill_ids: HashSet::new(),
            funding: Vec::new(),
            funding_keys: HashSet::new(),
            notices: VecDeque::new(),
            notices_pushed: 0,
            margin_refusal: (0, String::new()),
            conn: [Conn::default(); 2],
            history_fetched: false,
            last_meta_fetch: 0,
            last_account_poll: 0,
            last_slow_poll: 0,
            last_rate_notice: 0,
        }
    }

    pub fn auth(&self) -> Auth {
        if self.session.is_some() {
            return Auth::Unlocked;
        }
        if self.unlocking {
            return Auth::Unlocking;
        }
        match &self.keystore_header {
            None => Auth::NoKeystore,
            Some(k) if now_ms() >= k.valid_until_ms => Auth::Expired,
            Some(_) => self.unlock_error.clone().map_or(Auth::Locked, Auth::Failed),
        }
    }

    pub fn asset(&self, coin: &str) -> Option<(u32, &AssetInfo)> {
        self.index.get(coin).map(|&i| (i as u32, &self.universe[i]))
    }

    pub fn sz_decimals(&self, coin: &str) -> u8 {
        self.asset(coin).map_or(0, |(_, a)| a.sz_decimals)
    }

    pub fn market(&self) -> Option<&Market> {
        self.markets.get(&self.coin)
    }

    pub fn context(&self, coin: &str) -> Option<&AssetCtx> {
        let selected = self.market().filter(|_| coin == self.coin).map(|m| &m.ctx);
        selected.filter(|c| c.mark_px > 0).or_else(|| self.contexts.get(*self.index.get(coin)?)).filter(|c| c.mark_px > 0)
    }

    pub fn has_contexts(&self) -> bool {
        !self.contexts.is_empty() && !self.universe.is_empty()
    }

    pub fn leverage(&self, coin: &str) -> Option<(u32, bool)> {
        self.account.as_ref()?;
        let held = self.position(coin).map(|p| &p.leverage);
        held.or_else(|| self.asset_data.as_ref().filter(|(c, _)| c == coin).map(|(_, d)| &d.leverage)).filter(|l| l.value > 0).map(|l| (l.value, l.is_cross()))
    }

    pub fn by_volume(&self) -> Vec<String> {
        let mut listed: Vec<(i64, &String)> =
            self.universe.iter().filter(|a| !a.is_delisted).map(|a| (self.context(&a.name).map_or(0, |c| c.day_ntl_vlm), &a.name)).collect();
        listed.sort_by_key(|(volume, _)| std::cmp::Reverse(*volume));
        listed.into_iter().map(|(_, name)| name.clone()).collect()
    }

    fn is_perp(&self, coin: &str) -> bool {
        self.universe.is_empty() || self.index.contains_key(coin)
    }

    fn perps<T: HasCoin>(&self, rows: Vec<T>) -> Vec<T> {
        rows.into_iter().filter(|row| self.is_perp(row.coin())).collect()
    }

    pub fn notice(&mut self, level: u8, text: impl Into<String>) {
        if self.notices.len() == NOTICE_CAP {
            self.notices.pop_front();
        }
        self.notices.push_back(Notice { level, text: text.into() });
        self.notices_pushed += 1;
    }

    fn master(&self) -> Option<String> {
        self.session.as_ref().map(|s| s.master_address())
    }

    pub fn apply(&mut self, event: Event) {
        if self.signed_out && event.is_account() {
            return;
        }
        match event {
            Event::Contexts(contexts) => self.contexts = contexts,
            Event::Meta(universe) => {
                self.index = universe.iter().enumerate().map(|(i, a)| (a.name.clone(), i)).collect();
                let start = self.start_coin.take();
                let listed = || universe.iter().filter(|a| !a.is_delisted);
                let initial = listed()
                    .find(|a| Some(&a.name) == start.as_ref())
                    .or_else(|| listed().find(|a| a.name == "BTC"))
                    .or_else(|| listed().next())
                    .map(|a| a.name.clone());
                self.universe = universe;
                if let (Some(coin), true) = (initial, self.coin.is_empty()) {
                    self.select(&coin);
                }
            }
            Event::Book { coin, time, bids, asks } => {
                let market = self.markets.entry(coin).or_default();
                (market.bids, market.asks, market.book_time) = (bids, asks, time);
                market.book_clock.tick();
            }
            Event::Bbo { coin, time, bid, ask } => {
                let market = self.markets.entry(coin).or_default();
                (market.bid, market.ask, market.bbo_time) = (bid, ask, time);
                market.bbo_clock.tick();
            }
            Event::Ctx { coin, ctx } => {
                let market = self.markets.entry(coin).or_default();
                market.ctx = ctx;
                market.ctx_clock.tick();
            }
            Event::Trades(trades) => {
                for trade in trades {
                    let market = self.markets.entry(trade.coin.clone()).or_default();
                    for (i, (_, width)) in INTERVALS[..FIRST_VENUE].iter().enumerate() {
                        fold_trade(&mut market.candles[i], &trade, *width);
                    }
                    if market.trades.len() == 512 {
                        market.trades.pop_front();
                    }
                    market.trades.push_back(trade);
                }
            }
            Event::Candles { coin, interval, candles, snapshot } => {
                let Some(i) = INTERVALS.iter().position(|(name, _)| *name == interval) else { return };
                let series = &mut self.markets.entry(coin).or_default().candles[i];
                if snapshot {
                    backfill(series, &candles);
                } else {
                    candles.into_iter().for_each(|c| apply_candle(series, c));
                }
            }
            Event::Account(mut state) => {
                if state.time < self.account_time {
                    return;
                }
                self.account_time = state.time;
                state.asset_positions.retain(|p| self.is_perp(&p.position.coin));
                self.account = Some(state);
                if !self.history_fetched {
                    if let Some(user) = self.master() {
                        self.history_fetched = true;
                        self.venue.fetch(Fetch::Fills(user.clone()));
                        self.venue.fetch(Fetch::Funding(user.clone()));
                        self.venue.fetch(Fetch::History(user));
                        self.last_account_poll = 0;
                    }
                }
            }
            Event::Spot { total, hold } => self.spot = Some((total, hold)),
            Event::Pooled(pooled) => self.pooled = Some(pooled),
            Event::AssetData { coin, data } => self.asset_data = Some((coin, data)),
            Event::Fees(fees) => self.fees = Some(fees),
            Event::RateBudget(remaining) => self.rate_budget = Some(remaining),
            Event::RateLimited => {
                let now = now_ms();
                if now - self.last_rate_notice >= 10_000 {
                    self.last_rate_notice = now;
                    self.notice(1, "rate limited by the venue -- retrying");
                }
            }
            Event::OpenOrders(orders) => {
                self.open_orders = orders
                    .into_iter()
                    .filter(|o| self.is_perp(&o.coin))
                    .map(|mut o| {
                        o.status = Status::Open;
                        o
                    })
                    .collect();
                let recent: Vec<(bool, Order)> = self
                    .live
                    .iter()
                    .filter(|(at, ..)| at.elapsed().as_millis() <= 2_000)
                    .map(|(_, open, o)| (*open, o.clone()))
                    .collect();
                for (open, order) in recent {
                    if open { self.upsert_open(order) } else { self.open_orders.retain(|o| o.oid != order.oid) }
                }
            }
            Event::OrderUpdates(orders) => {
                for mut order in self.perps(orders) {
                    if order.status == Status::Open {
                        self.note_live(true, &order);
                        self.upsert_open(order);
                        continue;
                    }
                    if let Some(prior) = self.open_orders.iter().find(|o| o.oid == order.oid) {
                        order.reduce_only |= prior.reduce_only;
                        if prior.is_trigger && !order.is_trigger {
                            order.is_trigger = true;
                            order.trigger_px = prior.trigger_px;
                            order.order_type = prior.order_type.clone();
                        }
                    }
                    self.open_orders.retain(|o| o.oid != order.oid);
                    self.note_live(false, &order);
                    self.record(order);
                }
            }
            Event::History(orders) => {
                for order in self.perps(orders) {
                    self.record(order);
                }
            }
            Event::Fills(fills) => {
                for fill in self.perps(fills) {
                    if self.fill_ids.insert(fill.tid) || fill.tid == 0 {
                        time_insert(&mut self.fills, fill, FILL_CAP, |f| f.time);
                    }
                }
            }
            Event::Funding(rows) => {
                for row in self.perps(rows) {
                    if self.funding_keys.insert((row.coin.clone(), row.time)) {
                        time_insert(&mut self.funding, row, FUNDING_CAP, |f| f.time);
                    }
                }
            }
            Event::Rejected { coin, reason } => {
                self.notice(2, format!("order rejected: {reason}"));
                if !self.signed_out {
                    self.push_history(Order { coin, status: Status::Rejected, err: reason, ..Order::default() });
                }
            }
            Event::LeverageSet(refusal) => {
                if let Some(reason) = refusal {
                    eprintln!("parsec: leverage not changed: {reason}");
                    self.notice(2, format!("leverage not changed: {reason}"));
                    self.margin_refusal = (self.margin_refusal.0 + 1, reason);
                }
                self.fetch_asset_data();
            }
            Event::Conn { user, up, rtt_us, reconnects } => self.on_conn(user, up, rtt_us, reconnects),
            Event::Notice(level, text) => {
                if level >= 2 {
                    eprintln!("parsec: {text}");
                }
                self.notice(level, text);
            }
            Event::Unlocked(session) => {
                self.venue.watch_account(session.master_address());
                self.session = Some(session);
                self.signed_out = false;
                self.unlocking = false;
                self.unlock_error = None;
                self.setup = Setup::Idle;
                self.keystore_header = keystore::Keystore::read(&self.keystore);
            }
            Event::UnlockFailed(reason) => {
                self.unlocking = false;
                self.unlock_error = Some(reason);
            }
            Event::Setup(progress) => self.setup = Setup::Working(progress),
            Event::SetupFailed(reason) => self.setup = Setup::Failed(reason),
            Event::Transfer(progress) => {
                match &progress {
                    Progress::Working(_) => {}
                    Progress::Done(text) => self.notice(0, text.clone()),
                    Progress::Failed(text) => self.notice(2, text.clone()),
                }
                self.transfer = Some(progress);
            }
            Event::Arbitrum(balances) => self.arbitrum = Some(balances),
        }
    }

    fn on_conn(&mut self, user: bool, up: bool, rtt_us: u32, reconnects: u32) {
        let conn = &mut self.conn[user as usize];
        let (was_up, was_seen) = (conn.up, conn.seen);
        conn.seen = true;
        conn.up = up;
        conn.reconnects = reconnects;
        if rtt_us != 0 {
            conn.rtt_us = rtt_us;
        }
        if !up || was_up {
            return;
        }
        if user {
            if self.history_fetched {
                if let Some(user) = self.master() {
                    self.venue.fetch(Fetch::History(user));
                }
            }
        } else if was_seen {
            let shown: HashSet<&(String, usize)> = self.charts.iter().collect();
            self.candle_subs.retain(|key| shown.contains(key));
            for (coin, interval) in self.candle_subs.clone() {
                self.fetch_candles(&coin, interval);
            }
            self.sync_subs();
        }
    }

    fn note_live(&mut self, open: bool, order: &Order) {
        if self.live.len() == 64 {
            self.live.pop_front();
        }
        self.live.push_back((Instant::now(), open, order.clone()));
    }

    fn upsert_open(&mut self, order: Order) {
        match self.open_orders.iter_mut().find(|o| o.oid == order.oid) {
            Some(held) => {
                let mut merged = order;
                merged.reduce_only = held.reduce_only;
                if held.is_trigger && !merged.is_trigger {
                    merged.is_trigger = true;
                    merged.trigger_px = held.trigger_px;
                    merged.order_type = held.order_type.clone();
                }
                *held = merged;
            }
            None => self.open_orders.push(order),
        }
    }

    fn record(&mut self, order: Order) {
        if order.status == Status::Rejected {
            if let Some(newest) = self.history.back_mut() {
                if newest.status == Status::Rejected && newest.oid == 0 && !newest.err.is_empty() && newest.coin == order.coin {
                    let reason = std::mem::take(&mut newest.err);
                    *newest = Order { err: reason, ..order };
                    return;
                }
            }
        }
        self.push_history(order);
    }

    fn push_history(&mut self, order: Order) {
        if order.oid != 0 {
            if let Some(seen) = self.history.iter_mut().rev().find(|o| o.oid == order.oid && o.status == order.status) {
                if (seen.timestamp == 0 && order.timestamp != 0) || (!seen.is_trigger && order.is_trigger) {
                    *seen = order;
                }
                return;
            }
        }
        if self.history.len() == HISTORY_CAP {
            self.history.pop_front();
        }
        self.history.push_back(order);
    }

    pub fn tick(&mut self) {
        let now = now_ms();
        if self.universe.is_empty() && now - self.last_meta_fetch >= 5_000 {
            self.last_meta_fetch = now;
            self.venue.fetch(Fetch::Meta);
        }
        if now - self.last_account_poll < 4_000 {
            return;
        }
        self.last_account_poll = now;
        let Some(user) = self.master() else { return };
        self.venue.fetch(Fetch::Account(user.clone()));
        self.venue.fetch(Fetch::OpenOrders(user.clone()));
        self.venue.fetch(Fetch::Spot(user.clone()));
        self.fetch_asset_data();
        if now - self.last_slow_poll >= 60_000 {
            self.last_slow_poll = now;
            self.venue.fetch(Fetch::Fees(user.clone()));
            self.venue.fetch(Fetch::Pooled(user.clone()));
            self.venue.fetch(Fetch::RateLimit(user));
        }
    }

    fn fetch_asset_data(&self) {
        if let (Some(user), false) = (self.master(), self.coin.is_empty()) {
            self.venue.fetch(Fetch::AssetData { user, coin: self.coin.clone() });
        }
    }

    fn fetch_candles(&self, coin: &str, interval: usize) {
        let (name, width_ms) = INTERVALS[interval];
        self.venue.fetch(Fetch::Candles { coin: coin.to_string(), interval: name, width_ms });
    }

    fn streams(&self) -> [Value; 4] {
        let coin = &self.coin;
        [
            json!({"type": "bbo", "coin": coin}),
            l2_payload(coin, self.aggregation),
            json!({"type": "trades", "coin": coin}),
            json!({"type": "activeAssetCtx", "coin": coin}),
        ]
    }

    pub fn select(&mut self, coin: &str) {
        if coin == self.coin || self.asset(coin).is_none() {
            return;
        }
        self.coin = coin.to_string();
        self.asset_data = None;
        self.sync_subs();
        if self.account.is_some() {
            self.fetch_asset_data();
        }
    }

    pub fn set_charts(&mut self, charts: &[(String, usize)]) {
        if self.charts == charts {
            return;
        }
        self.charts = charts.to_vec();
        let shown: HashSet<&str> = charts.iter().map(|(coin, _)| coin.as_str()).collect();
        self.candle_subs.retain(|(coin, _)| shown.contains(coin.as_str()));
        let fresh: Vec<(String, usize)> =
            charts.iter().filter(|(_, i)| *i >= FIRST_VENUE).filter(|key| self.candle_subs.insert((*key).clone())).cloned().collect();
        self.sync_subs();
        for (coin, interval) in fresh {
            self.fetch_candles(&coin, interval);
        }
    }

    pub fn set_aggregation(&mut self, aggregation: usize) {
        if aggregation != self.aggregation {
            self.aggregation = aggregation;
            self.sync_subs();
        }
    }

    fn wanted_subs(&self) -> Vec<Value> {
        let mut wanted: Vec<Value> = if self.coin.is_empty() { Vec::new() } else { self.streams().into() };
        let candles = self.candle_subs.iter().map(|(coin, i)| candle_payload(coin, *i));
        let trades = self.charts.iter().filter(|(_, i)| *i < FIRST_VENUE).map(|(coin, _)| json!({"type": "trades", "coin": coin}));
        for payload in candles.chain(trades) {
            if !wanted.contains(&payload) {
                wanted.push(payload);
            }
        }
        if !self.coin.is_empty() {
            wanted.push(json!({"type": "pac"}));
        }
        wanted
    }

    fn sync_subs(&mut self) {
        let wanted = self.wanted_subs();
        let (kept, gone): (Vec<Value>, Vec<Value>) = std::mem::take(&mut self.subs).into_iter().partition(|p| wanted.contains(p));
        for payload in gone {
            self.venue.unsubscribe(payload.clone());
            self.drop_data(&payload);
        }
        for payload in &wanted {
            if !kept.contains(payload) {
                self.venue.subscribe(payload.clone());
            }
        }
        self.subs = wanted;
    }

    fn drop_data(&mut self, payload: &Value) {
        let coin = payload["coin"].as_str().or_else(|| payload["c"].as_str()).unwrap_or_default();
        let Some(market) = self.markets.get_mut(coin) else { return };
        match payload["type"].as_str().unwrap_or_default() {
            "l2" => market.reset_book(),
            "bbo" => {
                (market.bid, market.ask, market.bbo_time) = (None, None, 0);
                market.bbo_clock = FeedClock::default();
            }
            "activeAssetCtx" => market.ctx_clock = FeedClock::default(),
            "trades" => {
                market.trades.clear();
                market.candles[..FIRST_VENUE].iter_mut().for_each(Vec::clear);
            }
            "candle" => {
                if let Some(i) = INTERVALS.iter().position(|(name, _)| payload["interval"] == *name) {
                    market.candles[i].clear();
                }
            }
            _ => {}
        }
    }

    pub fn position(&self, coin: &str) -> Option<&Position> {
        self.account.as_ref()?.asset_positions.iter().map(|p| &p.position).find(|p| p.coin == coin)
    }

    pub fn positions(&self) -> impl Iterator<Item = &Position> {
        self.account.iter().flat_map(|a| a.asset_positions.iter().map(|p| &p.position))
    }

    pub fn live_mark(&self, coin: &str) -> i64 {
        if coin != self.coin {
            return 0;
        }
        self.market().map_or(0, |m| m.ctx.mark_px)
    }

    pub fn liquidation(&self, p: &Position) -> (i64, bool) {
        if p.liquidation_px > 0 {
            return (p.liquidation_px, false);
        }
        let rate = self.asset(&p.coin).map_or(0, |(_, a)| maintenance_rate(a.max_leverage));
        let Some(account) = &self.account else { return (0, false) };
        if p.szi == 0 || p.entry_px <= 0 || rate <= 0 {
            return (0, false);
        }
        let estimate = if p.leverage.is_cross() {
            cross_liquidation(Some(p), self.cross_equity(account), account.cross_maintenance_margin_used, p.entry_px, p.szi, rate)
        } else {
            isolated_liquidation(Some(p), 0, p.entry_px, p.szi, p.leverage.value, rate)
        };
        (estimate, estimate > 0)
    }

    pub fn marks(&self) -> Option<Marks> {
        let a = self.account.as_ref()?;
        let mut marks = Marks {
            account_value: a.margin_summary.account_value,
            cross_account_value: a.cross_margin_summary.account_value,
            total_margin_used: a.margin_summary.total_margin_used,
            total_ntl_pos: a.margin_summary.total_ntl_pos,
            withdrawable: a.withdrawable,
            cross_maintenance: a.cross_maintenance_margin_used,
        };
        if let Some(p) = self.position(&self.coin) {
            let rate = self.asset(&p.coin).map_or(0, |(_, a)| maintenance_rate(a.max_leverage));
            apply_live_mark(&mut marks, p, self.live_mark(&p.coin), rate);
        }
        Some(marks)
    }

    fn undeployed(&self, account_value: i64) -> i64 {
        self.spot.filter(|_| self.pooled == Some(true)).map_or(0, |(total, _)| (total - account_value).max(0))
    }

    pub fn cross_equity(&self, account: &Clearinghouse) -> i64 {
        account.cross_margin_summary.account_value + self.undeployed(account.margin_summary.account_value)
    }

    pub fn free_collateral(&self) -> i64 {
        match self.asset_data.as_ref().filter(|(coin, _)| *coin == self.coin) {
            Some((_, data)) => data.available(true).min(data.available(false)),
            None => self.withdrawable().unwrap_or(0),
        }
    }

    pub fn cash_collateral(&self) -> i64 {
        let Some(a) = &self.account else { return 0 };
        let (unrealized, cost): (i64, i64) = self.positions().map(|p| (p.unrealized_pnl, cost_basis(p))).fold((0, 0), |s, x| (s.0 + x.0, s.1 + x.1));
        let value = a.margin_summary.account_value;
        (self.undeployed(value) + (value - unrealized) - cost).min(self.free_collateral()).max(0)
    }

    pub fn realized_total(&self) -> Realized {
        let mut out = Realized::default();
        for f in &self.fills {
            out.pnl += f.closed_pnl - f.fee;
            out.fees += f.fee;
            out.fills += 1;
        }
        out
    }

    pub fn realized(&self, coin: &str, szi: i64) -> Realized {
        realized_since_open(szi, self.fills.iter().rev().filter(|f| f.coin == coin))
    }

    pub fn funding_total(&self) -> i64 {
        self.funding.iter().map(|f| f.usdc).sum()
    }

    pub fn place(&self, coin: &str, orders: Vec<OrderWire>, grouping: &'static str) -> bool {
        let Some(session) = self.session.clone() else { return false };
        let coins = vec![coin.to_string(); orders.len()];
        self.venue.place(session, coins, orders, grouping);
        true
    }

    pub fn cancel(&self, order: &Order) {
        if let (Some(session), Some((asset, _))) = (self.session.clone(), self.asset(&order.coin)) {
            self.venue.cancel(session, vec![(order.coin.clone(), asset, order.oid)]);
        }
    }

    pub fn cancel_all(&self) {
        if let Some(session) = self.session.clone() {
            self.venue.cancel_all(session, self.universe.iter().map(|a| a.name.clone()).collect());
        }
    }

    pub fn set_leverage(&self, coin: &str, leverage: u32, cross: bool) {
        if let (Some(session), Some((asset, _)), true) = (self.session.clone(), self.asset(coin), self.account.is_some()) {
            self.venue.set_leverage(session, asset, cross, leverage);
        }
    }

    pub fn unlock(&mut self, passphrase: Zeroizing<String>) {
        self.unlocking = true;
        self.unlock_error = None;
        self.venue.unlock(self.keystore.clone(), passphrase);
    }

    pub fn connect(&mut self, master_key: Zeroizing<String>, passphrase: Zeroizing<String>) {
        self.setup = Setup::Working("Generating agent wallet...".into());
        self.venue.connect(self.keystore.clone(), master_key, passphrase);
    }

    pub fn withdrawable(&self) -> Option<i64> {
        if self.pooled? {
            self.spot.map(|(total, hold)| (total - hold).min(total).max(0))
        } else {
            self.account.as_ref().map(|a| a.withdrawable.max(0))
        }
    }

    pub fn fetch_transfer_balances(&mut self) {
        if let Some(session) = &self.session {
            self.arbitrum = self.arbitrum.filter(Option::is_some);
            self.venue.arbitrum_balances(session.master());
            self.venue.fetch(Fetch::Pooled(session.master_address()));
        }
    }

    pub fn withdraw(&mut self, key: Zeroizing<String>, amount: i64) {
        if let Some(session) = self.session.clone() {
            self.transfer = Some(Progress::Working("Signing the withdrawal...".into()));
            self.venue.withdraw(session, key, amount);
        }
    }

    pub fn deposit(&mut self, key: Zeroizing<String>, amount: i64) {
        if let Some(session) = self.session.clone() {
            self.transfer = Some(Progress::Working("Checking your Arbitrum wallet...".into()));
            self.venue.deposit(session, key, amount);
        }
    }

    pub fn transferring(&self) -> bool {
        matches!(self.transfer, Some(Progress::Working(_)))
    }

    pub fn disconnect(&mut self) {
        if self.transferring() || self.session.take().is_none() {
            return;
        }
        self.venue.forget_account();
        self.signed_out = true;
        self.keystore_header = keystore::Keystore::read(&self.keystore);
        (self.account, self.account_time, self.spot, self.asset_data, self.fees, self.rate_budget) = (None, 0, None, None, None, None);
        (self.transfer, self.arbitrum, self.pooled) = (None, None, None);
        self.open_orders.clear();
        self.live.clear();
        self.history.clear();
        self.fills.clear();
        self.fill_ids.clear();
        self.funding.clear();
        self.funding_keys.clear();
        self.conn[1] = Conn::default();
        self.history_fetched = false;
        (self.last_account_poll, self.last_slow_poll) = (0, 0);
    }

    pub fn reset(&mut self) -> Result<(), String> {
        if self.session.is_some() || self.unlocking {
            return Err("cannot reset while an account is unlocked; disconnect it first".into());
        }
        keystore::reset(&self.keystore)?;
        self.keystore_header = None;
        self.unlock_error = None;
        Ok(())
    }
}

fn l2_payload(coin: &str, aggregation: usize) -> Value {
    let (sig_figs, mantissa) = AGGREGATIONS[aggregation];
    json!({"type": "l2", "c": coin, "s": (sig_figs > 0).then_some(sig_figs), "m": (mantissa > 0).then_some(mantissa)})
}

fn candle_payload(coin: &str, interval: usize) -> Value {
    json!({"type": "candle", "coin": coin, "interval": INTERVALS[interval].0})
}

pub fn seconds_to_funding(now_ms: u64) -> u64 {
    (3_600_000 - now_ms % 3_600_000) / 1000
}
