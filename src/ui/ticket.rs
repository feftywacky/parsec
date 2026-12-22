use super::dialogs::para;
use super::input::{InputEvent, TextInput};
use super::theme::*;
use super::{Drag, Parsec, Popup};
use crate::model::{
    self, Model, blended_entry, estimated_liquidation, fee_estimate, initial_margin, maintenance_margin,
    maintenance_rate, qty_from_notional, stop_beyond_liquidation, sweep,
};
use crate::num::{self, SCALE, SLIPPAGE_BPS, notional};
use crate::venue::now_ms;
use crate::venue::wire::{Level, OrderWire};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, Default, PartialEq)]
enum SizeBy {
    #[default]
    Coins,
    Usd,
    Pct,
}

#[derive(Clone, Copy, Default)]
struct SizeIntent {
    by: SizeBy,
    coins: i64,
    usd: i64,
    pct: i64,
}

fn resolve_size(intent: SizeIntent, price: i64, max_qty: i64) -> i64 {
    match intent.by {
        SizeBy::Usd => qty_from_notional(intent.usd, price),
        SizeBy::Pct if max_qty <= 0 => 0,
        SizeBy::Pct => (max_qty as i128 * intent.pct.clamp(0, 100) as i128 / 100) as i64,
        SizeBy::Coins => intent.coins.max(0),
    }
}

fn pct_of_max(size: i64, max_qty: i64) -> i64 {
    if size <= 0 || max_qty <= 0 { 0 } else { ((size as i128 * 100 / max_qty as i128) as i64).min(100) }
}

fn typed(text: &str) -> Option<i64> {
    if text.trim().is_empty() { Some(0) } else { num::input(text) }
}

fn usd_plain(value: i64) -> String {
    let value = value.max(0);
    format!("{}.{:02}", value / SCALE, value % SCALE / (SCALE / 100))
}

fn pct_text(pct_1e8: i64) -> String {
    let mag = pct_1e8.abs();
    format!("{}.{:02}", mag * 100 / SCALE, mag * 100 % SCALE * 100 / SCALE)
}

#[derive(Default)]
struct TicketLeg {
    present: bool,
    valid: bool,
    trigger: i64,
    px_pct: i64,
    pct: i64,
    pnl: i64,
    error: &'static str,
}

#[allow(clippy::too_many_arguments)]
fn ticket_leg(text: &str, pct_unit: bool, is_tp: bool, is_buy: bool, entry: i64, sz: i64, leverage: u32, szd: u8) -> TicketLeg {
    let mut leg = TicketLeg { present: !text.is_empty(), ..Default::default() };
    let fail = |mut leg: TicketLeg, error| {
        leg.error = error;
        leg
    };
    if !leg.present {
        return leg;
    }
    if entry <= 0 {
        return fail(leg, "no entry price yet");
    }
    let above = is_buy == is_tp;
    let lev = leverage.max(1);
    let raw = if pct_unit {
        let Some(pct) = num::input(text).filter(|v| *v > 0) else { return fail(leg, "percent must be a positive number") };
        let delta = (entry as i128 * pct as i128 / (100 * SCALE as i128 * lev as i128)) as i64;
        let raw = if above { entry + delta } else { entry - delta };
        if raw <= 0 {
            return fail(leg, "percent is larger than the whole position");
        }
        raw
    } else {
        match num::input(text).filter(|v| *v > 0) {
            Some(v) => v,
            None => return fail(leg, "trigger must be a positive price"),
        }
    };
    leg.trigger = num::passive_px(raw, !is_buy, szd);
    if leg.trigger <= 0 {
        return fail(leg, "trigger rounds to zero at this tick size");
    }
    if above && leg.trigger <= entry {
        return fail(leg, if is_tp { "take profit must be above the entry price" } else { "stop loss must be above the entry price" });
    }
    if !above && leg.trigger >= entry {
        return fail(leg, if is_tp { "take profit must be below the entry price" } else { "stop loss must be below the entry price" });
    }
    leg.px_pct = ((leg.trigger - entry) as i128 * SCALE as i128 / entry as i128) as i64;
    leg.pct = model::roe_from_price_move(leg.px_pct, lev);
    if !is_buy {
        leg.pct = -leg.pct;
    }
    leg.pnl = if is_buy { notional(leg.trigger - entry, sz) } else { notional(entry - leg.trigger, sz) };
    leg.valid = true;
    leg
}

#[derive(Clone, Copy)]
struct Submission {
    asset: u32,
    szd: u8,
    is_buy: bool,
    px: i64,
    sz: i64,
    reduce_only: bool,
    market: bool,
    tp: Option<i64>,
    sl: Option<i64>,
    limit_legs: bool,
}

pub struct Ticket {
    px: Entity<TextInput>,
    sz: Entity<TextInput>,
    tp: Entity<TextInput>,
    sl: Entity<TextInput>,
    px_value: i64,
    sz_value: i64,
    size: SizeIntent,
    size_in_usd: bool,
    pct_slider: i64,
    is_buy: bool,
    market: bool,
    reduce_only: bool,
    cross: bool,
    leverage: u32,
    tpsl: bool,
    tpsl_limit: bool,
    tp_pct: bool,
    sl_pct: bool,
    settings_coin: String,
    settings_touched: bool,
    pending_margin: Option<(String, u32, bool)>,
    seen_refusals: u64,
    pub note: Option<(String, bool, u64)>,
}

fn max_leverage(m: &Model) -> u32 {
    m.asset(&m.coin).map(|(_, a)| a.max_leverage).filter(|l| *l > 0).unwrap_or(50)
}

impl Ticket {
    pub fn new(cx: &mut Context<Parsec>) -> Self {
        let px = cx.new(|cx| TextInput::new(cx, "", false));
        let sz = cx.new(|cx| TextInput::new(cx, "", false));
        let tp = cx.new(|cx| TextInput::new(cx, "", false));
        let sl = cx.new(|cx| TextInput::new(cx, "", false));
        cx.subscribe(&px, |this, input, event: &InputEvent, cx| {
            if let (InputEvent::Edited, Some(v)) = (event, typed(input.read(cx).text())) {
                this.ticket.px_value = v;
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&sz, |this, input, event: &InputEvent, cx| {
            if let (InputEvent::Edited, Some(v)) = (event, typed(input.read(cx).text())) {
                let t = &mut this.ticket;
                if t.size_in_usd {
                    t.size = SizeIntent { by: SizeBy::Usd, usd: v, ..t.size };
                } else {
                    t.size = SizeIntent { by: SizeBy::Coins, coins: v, ..t.size };
                    t.sz_value = v;
                }
            }
            cx.notify();
        })
        .detach();
        for input in [&tp, &sl] {
            cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        }
        Self {
            px,
            sz,
            tp,
            sl,
            px_value: 0,
            sz_value: 0,
            size: SizeIntent::default(),
            size_in_usd: false,
            pct_slider: 0,
            is_buy: true,
            market: false,
            reduce_only: false,
            cross: true,
            leverage: 10,
            tpsl: false,
            tpsl_limit: false,
            tp_pct: false,
            sl_pct: false,
            settings_coin: String::new(),
            settings_touched: false,
            pending_margin: None,
            seen_refusals: 0,
            note: None,
        }
    }

    pub fn pick_price(&mut self, px: i64, m: &Model, cx: &mut Context<Parsec>) {
        self.px_value = px;
        self.market = false;
        let text = num::px(px, m.sz_decimals(&m.coin));
        self.px.update(cx, |input, cx| input.set(&text, cx));
    }

    pub fn set_pct(&mut self, pct: i64, _: &Model, _: &mut Context<Parsec>) {
        self.size = SizeIntent { by: SizeBy::Pct, pct, ..self.size };
        self.pct_slider = pct;
    }

    pub fn set_leverage(&mut self, fraction: f32, m: &Model) {
        let max = max_leverage(m);
        self.leverage = 1 + ((max - 1) as f32 * fraction).round() as u32;
        self.settings_touched = true;
    }

    pub fn request_margin_setting(&mut self, m: &Model) {
        let coin = m.coin.clone();
        let position = m.position(&coin).map(|p| (p.leverage.value, p.leverage.is_cross()));
        let current = position.or_else(|| m.asset_data.as_ref().filter(|(c, _)| *c == coin).map(|(_, d)| (d.leverage.value, d.leverage.is_cross())));
        if current == Some((self.leverage, self.cross)) {
            return;
        }
        if position.is_some() {
            self.pending_margin = Some((coin, self.leverage, self.cross));
        } else {
            m.set_leverage(&coin, self.leverage, self.cross);
        }
    }

    pub fn cancel_margin_setting(&mut self) {
        if self.pending_margin.take().is_some() {
            self.settings_touched = false;
        }
    }

    fn size_text(&self, entry_ref: i64, szd: u8) -> String {
        match (self.sz_value > 0, self.size_in_usd) {
            (false, _) => String::new(),
            (true, true) => usd_plain(notional(entry_ref, self.sz_value)),
            (true, false) => num::qty(self.sz_value, szd),
        }
    }

    fn set_size_unit(&mut self, usd: bool, entry_ref: i64, szd: u8, cx: &mut Context<Parsec>) {
        if self.size_in_usd == usd {
            return;
        }
        self.size_in_usd = usd;
        if usd && self.size.by == SizeBy::Coins {
            self.size = SizeIntent { by: SizeBy::Usd, usd: notional(entry_ref, self.sz_value), ..self.size };
        } else if !usd && self.size.by == SizeBy::Usd {
            self.size = SizeIntent { by: SizeBy::Coins, coins: self.sz_value, ..self.size };
        }
        let text = self.size_text(entry_ref, szd);
        self.sz.update(cx, |input, cx| input.set(&text, cx));
    }

    fn set_margin_mode(&mut self, cross: bool, m: &Model) {
        if self.cross == cross {
            return;
        }
        if m.position(&m.coin).is_some() {
            let text = format!("Close the {} position to switch margin mode: Hyperliquid does not allow it while one is open", m.coin);
            self.note = Some((text, true, now_ms()));
            return;
        }
        self.cross = cross;
        self.settings_touched = true;
        self.request_margin_setting(m);
    }
}

fn kv(label: impl Into<SharedString>, value: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_2()
        .h(px(20.))
        .items_center()
        .child(txt(label, pal().muted))
        .child(txt(value, color))
}

impl Parsec {
    pub fn margin_modal(&mut self, cx: &mut Context<Self>) -> Option<(&'static str, f32, Vec<AnyElement>)> {
        let (coin, leverage, cross) = self.ticket.pending_margin.clone()?;
        let Some(p) = self.m.position(&coin).cloned() else {
            self.ticket.cancel_margin_setting();
            return None;
        };
        let szd = self.m.sz_decimals(&coin);
        let from = p.leverage.value;
        let effect = match (cross, leverage > from) {
            (false, true) => format!("The margin already posted stays with the position. Orders that add to it will post 1/{leverage} of their value."),
            (false, false) => "Hyperliquid refuses this unless the position already holds enough margin for the lower leverage.".to_string(),
            (true, true) => format!("Less of the account is held against the position. Orders that add to it will post 1/{leverage} of their value."),
            (true, false) => "More of the account is held against the position. Hyperliquid refuses this if the account cannot cover it.".to_string(),
        };
        let body = vec![
            txt(format!("Change {coin} leverage from {from}x to {leverage}x {}?", if cross { "cross" } else { "isolated" }), pal().text).into_any_element(),
            para(format!("This applies to your open {} of {} {coin}, not only to new orders. {effect}", if p.szi > 0 { "long" } else { "short" }, num::qty(p.szi.abs(), szd)), pal().muted).into_any_element(),
            div().h(px(1.)).bg(pal().border).my_1().into_any_element(),
            div()
                .flex()
                .gap_2()
                .child(button("leverage-yes", "Change leverage", true).on_click(cx.listener(move |this, _, _, cx| {
                    this.m.set_leverage(&coin, leverage, cross);
                    this.ticket.pending_margin = None;
                    cx.notify();
                })))
                .child(button("leverage-no", "Cancel", true).on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.cancel_margin_setting();
                    cx.notify();
                })))
                .into_any_element(),
        ];
        Some(("Change Leverage", 460., body))
    }

    fn submit_order(&mut self, s: Submission, coin: &str, cx: &mut Context<Self>) {
        let mut orders = vec![OrderWire::limit(s.asset, s.is_buy, s.px, s.sz, s.reduce_only, if s.market { "Ioc" } else { "Gtc" })];
        let mut grouping = "na";
        if s.tp.is_some() || s.sl.is_some() {
            grouping = "normalTpsl";
            for (trigger, is_tp) in [(s.tp, true), (s.sl, false)] {
                let Some(trigger) = trigger else { continue };
                let limit_px = if s.limit_legs { trigger } else { num::marketable_px(trigger, !s.is_buy, s.szd) };
                orders.push(OrderWire::trigger(s.asset, !s.is_buy, limit_px, trigger, s.sz, !s.limit_legs, is_tp));
            }
        }
        let legs = orders.len() - 1;
        let (text, error) = if self.m.place(coin, orders, grouping) {
            let t = &mut self.ticket;
            t.sz_value = 0;
            t.size = SizeIntent::default();
            t.pct_slider = 0;
            t.sz.update(cx, |input, cx| input.clear(cx));
            let side = if s.is_buy { "buy" } else { "sell" };
            let qty = num::qty(s.sz, s.szd);
            let price = num::px(s.px, s.szd);
            let market = if s.market { " (market)" } else { "" };
            (format!("Sent: {side} {qty} {coin} @ {price}{market}{}", if legs > 0 { " + TP/SL" } else { "" }), false)
        } else {
            ("Not sent: unlock the account to trade".to_string(), true)
        };
        self.m.notice(if error { 2 } else { 0 }, text.clone());
        self.ticket.note = Some((text, error, now_ms()));
        cx.notify();
    }

    pub fn ticket_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let coin = self.m.coin.clone();
        let Some(info) = self.m.asset(&coin).map(|(asset, a)| (asset, a.sz_decimals, a.max_leverage, a.isolated_only())) else {
            return div().p_3().child(txt("No instrument selected.", pal().muted)).into_any_element();
        };
        let (asset, szd, max_lev, only_isolated) = info;
        let max_lev = if max_lev > 0 { max_lev } else { 50 };
        let open = self.open;
        let m = &self.m;
        let t = &mut self.ticket;
        let position = m.position(&coin).cloned();

        if t.settings_coin != coin {
            t.settings_coin = coin.clone();
            t.settings_touched = false;
        }
        if t.seen_refusals != m.margin_refusal.0 {
            t.seen_refusals = m.margin_refusal.0;
            t.settings_touched = false;
            t.note = Some((format!("Leverage not changed: {}", m.margin_refusal.1), true, now_ms()));
        }
        let account = m.account.is_some();
        let asset_data = m.asset_data.as_ref().filter(|(c, _)| *c == coin).map(|(_, d)| d.clone()).filter(|_| account);
        let sizing_ready = asset_data.is_some();
        if let (false, Some(d)) = (t.settings_touched, &asset_data) {
            if d.leverage.value > 0 {
                t.leverage = d.leverage.value.min(max_lev);
            }
            t.cross = d.leverage.is_cross() && !only_isolated;
        }
        if only_isolated {
            t.cross = false;
        }
        t.leverage = t.leverage.clamp(1, max_lev);
        let is_buy = t.is_buy;

        let market = m.market();
        let (bid, ask, mid, ctx_mark) = market.map_or((0, 0, 0, 0), |mk| (mk.touch(false), mk.touch(true), mk.mid(), mk.ctx.mark_px));
        let touch = if is_buy { ask } else { bid };
        let mut sizing_ref = asset_data.as_ref().map_or(0, |d| d.mark_px);
        if sizing_ref <= 0 {
            sizing_ref = ctx_mark;
        }
        if sizing_ref <= 0 {
            sizing_ref = mid;
        }
        if t.market && touch > 0 {
            t.px_value = touch;
            let text = num::px(touch, szd);
            t.px.update(cx, |input, cx| input.set(&text, cx));
        }
        let market_mode = t.market;
        t.px.update(cx, |input, cx| {
            if input.disabled != market_mode {
                input.disabled = market_mode;
                cx.notify();
            }
        });
        let mut entry_ref = if t.market { touch } else { t.px_value };
        if entry_ref <= 0 {
            entry_ref = sizing_ref;
        }

        let max_qty = asset_data.as_ref().map_or(0, |d| d.max_trade_szs[if is_buy { 0 } else { 1 }]);
        let available_margin = m.marks().map_or(0, |mk| m.free_collateral(mk.withdrawable));
        let mut pct_ceiling = max_qty;
        if !sizing_ready && account && sizing_ref > 0 {
            pct_ceiling = (available_margin as i128 * t.leverage as i128 * SCALE as i128 / sizing_ref as i128).max(0) as i64;
        }
        t.size.coins = t.sz_value;
        t.sz_value = resolve_size(t.size, entry_ref, pct_ceiling);
        t.size.coins = t.sz_value;
        let sz_focused = t.sz.read(cx).is_focused(window);
        let typed_text = t.size.by != SizeBy::Pct && (t.size.by == SizeBy::Usd) == t.size_in_usd;
        if !typed_text && !sz_focused {
            let text = t.size_text(entry_ref, szd);
            t.sz.update(cx, |input, cx| input.set(&text, cx));
        }
        if t.size.by != SizeBy::Pct && pct_ceiling > 0 {
            t.pct_slider = pct_of_max(t.sz_value, pct_ceiling);
        }

        let reference = if touch > 0 { touch } else { mid };
        let (final_px, signed_px, have_price) = if t.market {
            if reference > 0 { (num::passive_px(reference, is_buy, szd), num::marketable_px(reference, is_buy, szd), true) } else { (0, 0, false) }
        } else {
            let p = num::passive_px(t.px_value, is_buy, szd);
            (p, p, p > 0)
        };

        let preview_sz = num::round_sz(t.sz_value, szd);
        let (tp_leg, sl_leg) = if t.tpsl {
            (
                ticket_leg(t.tp.read(cx).text(), t.tp_pct, true, is_buy, final_px, preview_sz, t.leverage, szd),
                ticket_leg(t.sl.read(cx).text(), t.sl_pct, false, is_buy, final_px, preview_sz, t.leverage, szd),
            )
        } else {
            (TicketLeg::default(), TicketLeg::default())
        };
        let tpsl_blocked = (tp_leg.present && !tp_leg.valid) || (sl_leg.present && !sl_leg.valid);

        let final_sz = num::round_sz(t.sz_value, szd);
        let order_value = if have_price { notional(final_px, final_sz) } else { 0 };
        let limit_crosses = !t.market && have_price && ((is_buy && ask > 0 && final_px >= ask) || (!is_buy && bid > 0 && final_px <= bid));
        if !t.px.read(cx).is_focused(window) && !t.market && have_price && t.px_value > 0 {
            t.px_value = final_px;
            let text = num::px(final_px, szd);
            t.px.update(cx, |input, cx| input.set(&text, cx));
        }
        if !sz_focused && final_sz != t.sz_value {
            t.sz_value = final_sz;
            if t.size.by != SizeBy::Usd {
                let text = t.size_text(entry_ref, szd);
                t.sz.update(cx, |input, cx| input.set(&text, cx));
            }
        }

        let levels: &[Level] = market.map_or(&[], |mk| if is_buy { &mk.asks } else { &mk.bids });
        let (mut fill_text, mut slip_text, mut fill_warning) = ("--".to_string(), "--".to_string(), String::new());
        let have_fill_model = have_price && final_sz > 0 && reference > 0;
        if have_fill_model {
            if t.market {
                let s = sweep(levels, is_buy, final_sz, 0, reference);
                if s.filled > 0 {
                    fill_text = num::px(s.avg_px, szd);
                    slip_text = num::pct(s.slippage_bps * (SCALE / 10_000), 2);
                }
                if s.unfilled > 0 {
                    fill_warning = format!("Book too thin: {} unfilled at visible depth", num::qty(s.unfilled, szd));
                }
            } else if !limit_crosses {
                fill_text = "rests in the book".into();
            } else {
                let s = sweep(levels, is_buy, final_sz, final_px, reference);
                if s.filled <= 0 {
                    fill_text = "crosses the book".into();
                } else {
                    fill_text = num::px(s.avg_px, szd);
                    slip_text = num::pct(s.slippage_bps * (SCALE / 10_000), 2);
                    if s.unfilled > 0 {
                        fill_warning = format!("{} of it rests at {}", num::qty(s.unfilled, szd), num::px(final_px, szd));
                    }
                }
            }
        }

        let available_mark = asset_data.as_ref().map(|d| d.mark_px).filter(|p| *p > 0).unwrap_or(ctx_mark);
        let fee_taker = t.market || limit_crosses;
        let fee_ready = account && m.fees.is_some();
        let fee_rate = m.fees.map_or(0, |f| if fee_taker { f.taker } else { f.maker });
        let est_fee = if fee_ready { fee_estimate(order_value, fee_rate) } else { 0 };

        let existing = position.as_ref().map_or(0, |p| p.szi);
        let signed_order = if is_buy { final_sz } else { -final_sz };
        let resulting = existing + signed_order;
        let mut preview_entry = final_px;
        if let (Some(p), true) = (&position, existing != 0 && resulting != 0 && signed_order != 0) {
            if (existing > 0) == (signed_order > 0) {
                preview_entry = blended_entry(p.entry_px, existing, final_px, signed_order);
            } else if (existing > 0) == (resulting > 0) {
                preview_entry = p.entry_px;
            }
        }
        let mut margin_required = 0;
        if !t.reduce_only && final_sz > 0 {
            let mark_px = if available_mark > 0 { available_mark } else { final_px };
            let only_reduces = existing != 0 && (existing > 0) != (signed_order > 0) && final_sz <= existing.abs();
            margin_required = if !(t.market || limit_crosses) {
                if only_reduces { 0 } else { initial_margin(notional(final_px, final_sz), t.leverage) }
            } else {
                let resulting_margin = initial_margin(notional(mark_px, resulting.abs()), t.leverage);
                let released = position.as_ref().filter(|p| existing != 0 && p.leverage.is_cross() == t.cross).map_or(0, |p| p.margin_used);
                (resulting_margin - released).max(0)
            };
        }
        let rate = maintenance_rate(max_lev);
        let mut liq_px = if resulting != 0 { position.as_ref().map_or(0, |p| p.liquidation_px.max(0)) } else { 0 };
        let mut liq_estimate = false;
        if let (Some(a), true) = (&m.account, have_price && resulting != 0 && rate > 0) {
            let resulting_value = notional(preview_entry, resulting.abs());
            let margin_available = if t.cross {
                let current = position.as_ref().filter(|p| p.leverage.is_cross()).map_or(0, |p| maintenance_margin(p.position_value, rate));
                let other = (a.cross_maintenance_margin_used - current).max(0);
                a.cross_margin_summary.account_value - other - maintenance_margin(resulting_value, rate)
            } else {
                let isolated = match &position {
                    Some(p) if !p.leverage.is_cross() => {
                        if existing != 0 && (existing > 0) == (signed_order > 0) {
                            p.margin_used + margin_required
                        } else if resulting != 0 && (existing > 0) == (resulting > 0) {
                            initial_margin(notional(p.entry_px, resulting.abs()), t.leverage)
                        } else {
                            initial_margin(resulting_value, t.leverage)
                        }
                    }
                    _ => initial_margin(resulting_value, t.leverage),
                };
                isolated - maintenance_margin(resulting_value, rate)
            };
            if margin_available >= 0 {
                let estimate = estimated_liquidation(preview_entry, resulting, margin_available, rate);
                if estimate > 0 {
                    liq_px = estimate;
                    liq_estimate = true;
                }
            }
        }

        let signed_in = m.session.is_some();
        let data_loading = account && !sizing_ready && !t.reduce_only;
        let margin_and_fee = if margin_required > 0 { margin_required + est_fee } else { 0 };
        let available_blocked = account && !t.reduce_only && have_price && margin_required > 0 && margin_and_fee > available_margin;
        let max_blocked = sizing_ready && !t.reduce_only && max_qty > 0 && final_sz > max_qty;
        let (blocked, blocked_color) = if !account {
            ((if signed_in { "Loading the account -- orders paused." } else { "Connect an account to trade." }).to_string(), pal().warn)
        } else if data_loading {
            ("Loading account limits -- opening orders are paused.".to_string(), pal().warn)
        } else if !have_price {
            ((if t.market { "Waiting for a quote." } else { "Enter a price." }).to_string(), pal().muted)
        } else if final_sz <= 0 {
            ("Enter a size.".to_string(), pal().muted)
        } else if available_blocked {
            (format!("Needs {} USDC more margin than is available.", num::usd(margin_and_fee - available_margin)), pal().ask)
        } else if max_blocked {
            let excess = final_sz - max_qty;
            (format!("Over the maximum order size by {} ({} USDC).", num::qty(excess, szd), num::usd(notional(final_px, excess))), pal().ask)
        } else if tpsl_blocked {
            let which = if tp_leg.present && !tp_leg.valid { "take profit" } else { "stop loss" };
            (format!("Fix or clear the {which} trigger: the venue rejects the whole order otherwise."), pal().ask)
        } else {
            (String::new(), pal().muted)
        };
        let submit_blocked = !have_price || final_sz <= 0 || !account || data_loading || available_blocked || max_blocked || tpsl_blocked;
        let note = t.note.clone().filter(|(_, _, at)| now_ms().saturating_sub(*at) <= 6_000);
        let submission = Submission {
            asset,
            szd,
            is_buy,
            px: signed_px,
            sz: final_sz,
            reduce_only: t.reduce_only,
            market: t.market,
            tp: (t.tpsl && tp_leg.valid).then_some(tp_leg.trigger),
            sl: (t.tpsl && sl_leg.valid).then_some(sl_leg.trigger),
            limit_legs: t.tpsl_limit,
        };

        let label_w = 84.;
        let pair = |a: Stateful<Div>, b: Stateful<Div>| div().flex().gap_2().child(a).child(b);
        let unit_label: SharedString = if t.size_in_usd { "USDC".into() } else { coin.clone().into() };
        let mid_enabled = mid > 0 && !t.market;
        let usd_unit = t.size_in_usd;
        let coin_unit_label = coin.clone();

        let leg_block = |input: &Entity<TextInput>, is_tp: bool, pct_unit: bool, leg: &TicketLeg, leverage: u32, cx: &mut Context<Self>| {
            let menu = if is_tp { Popup::TpUnit } else { Popup::SlUnit };
            let rewrite = leg.valid.then(|| (num::px(leg.trigger, szd), pct_text(leg.pct)));
            let hint = if leg.valid {
                let color = if leg.pnl >= 0 { pal().bid } else { pal().ask };
                let verb = if leg.pnl >= 0 { "gain" } else { "loss" };
                let (px_s, pct_s, move_s, pnl_s) = (num::px(leg.trigger, szd), num::pct(leg.pct, 2), num::pct(leg.px_pct, 2), num::usd(leg.pnl.abs()));
                let text = if leverage > 1 {
                    format!("= {px_s} ({pct_s}, {move_s} move) {verb} {pnl_s}")
                } else {
                    format!("= {px_s} ({pct_s}) {verb} {pnl_s}")
                };
                txt(text, color)
            } else if leg.present && !leg.error.is_empty() {
                txt(leg.error, pal().ask)
            } else {
                txt(if is_tp { "Leave empty for no take profit." } else { "Leave empty for no stop loss." }, pal().muted)
            };
            let options = [("price", false), ("%", true)].map(|(label, pct)| {
                let (input, rewrite) = (input.clone(), rewrite.clone());
                menu_item(SharedString::from(format!("leg-{is_tp}-{pct}")), label, pct == pct_unit).on_click(cx.listener(move |this, _, _, cx| {
                    this.open = None;
                    let flag = if is_tp { &mut this.ticket.tp_pct } else { &mut this.ticket.sl_pct };
                    if *flag != pct {
                        *flag = pct;
                        if let Some((price, percent)) = &rewrite {
                            let text = if pct { percent.clone() } else { price.clone() };
                            input.update(cx, |i, cx| i.set(&text, cx));
                        }
                    }
                    cx.notify();
                }))
            });
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().child(input.clone()))
                        .child(
                            div()
                                .child(dropdown(SharedString::from(format!("unit-{is_tp}")), if pct_unit { "%" } else { "price" }, 80.).on_click(cx.listener(move |this, _, w, cx| this.toggle(menu, w, cx))))
                                .when(open == Some(menu), |d| d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children(options)))),
                        )
                        .child(txt(if is_tp { "Take profit" } else { "Stop loss" }, pal().text).w(px(label_w))),
                )
                .child(hint.h(px(18.)).text_size(px(12.)).truncate())
        };
        let legs = t.tpsl.then(|| {
            let tp = leg_block(&t.tp, true, t.tp_pct, &tp_leg, t.leverage, cx);
            let sl = leg_block(&t.sl, false, t.sl_pct, &sl_leg, t.leverage, cx);
            div().flex().flex_col().gap_1().child(tp).child(sl)
        });

        let summary = {
            let usdc = |v: i64| format!("{} USDC", num::usd(v));
            let mut rows = vec![
                kv("Order value", usdc(order_value), pal().text).into_any_element(),
                kv("Margin required", usdc(margin_required), pal().text).into_any_element(),
                kv("Est. fill price", fill_text, if have_fill_model { pal().text } else { pal().muted }).into_any_element(),
                kv("Est. slippage", slip_text, if have_fill_model { pal().text } else { pal().muted }).into_any_element(),
            ];
            if t.market && have_price {
                rows.push(kv(format!("Worst price ({:.1}%)", SLIPPAGE_BPS as f64 / 100.), num::px(signed_px, szd), pal().text).into_any_element());
            }
            let fee_label = format!("Est. fee ({})", if fee_taker { "taker" } else { "maker" });
            rows.push(if fee_ready {
                kv(fee_label, format!("{} USDC", num::usd_fine(est_fee)), if est_fee <= 0 { pal().bid } else { pal().text }).into_any_element()
            } else {
                kv(fee_label, if signed_in { "loading..." } else { "--" }, pal().muted).into_any_element()
            });
            rows.push(if account {
                kv("Available margin", usdc(available_margin), if available_margin > 0 { pal().text } else { pal().warn }).into_any_element()
            } else {
                kv("Available margin", if signed_in { "loading..." } else { "--" }, pal().muted).into_any_element()
            });
            if account && m.positions().next().is_some() {
                rows.push(
                    div()
                        .id("cash")
                        .child(kv("USDC (cash)", usdc(m.cash_collateral(available_margin)), pal().muted))
                        .tooltip(tip("Available margin with open P&L stripped out: what would still be\nfree to trade if every open position were marked back to its entry.\nThe line above is what the venue will let an order through on; this\none is the money that is really in the account."))
                        .into_any_element(),
                );
            }
            if max_qty > 0 {
                let includes_close = existing != 0 && (existing > 0) != is_buy;
                let label = format!("Max {} {}x{}", if is_buy { "buy" } else { "sell" }, t.leverage, if includes_close { " +close" } else { "" });
                let tooltip = format!(
                    "{} of notional at the mark.{}",
                    usdc(if available_mark > 0 { notional(available_mark, max_qty) } else { 0 }),
                    if includes_close { "\nIncludes closing the open position: this size flattens it\nand opens the other way with the margin that frees up." } else { "" }
                );
                rows.push(div().id("max").child(kv(label, format!("{} {coin}", num::qty(max_qty, szd)), pal().text)).tooltip(tip(tooltip)).into_any_element());
            }
            rows.push(
                kv(
                    if liq_estimate { "Est. liquidation" } else { "Liquidation price" },
                    if liq_px > 0 { num::px(liq_px, szd) } else { "--".into() },
                    if liq_px > 0 { pal().warn } else { pal().muted },
                )
                .into_any_element(),
            );
            rows
        };
        let mut warnings = Vec::new();
        if !fill_warning.is_empty() {
            warnings.push(txt(fill_warning, pal().warn).whitespace_normal());
        }
        if sl_leg.valid && stop_beyond_liquidation(sl_leg.trigger, liq_px, resulting) {
            warnings.push(
                txt(
                    format!(
                        "Stop {} is past the {}liquidation price {} -- you are liquidated before the stop can trigger",
                        num::px(sl_leg.trigger, szd),
                        if liq_estimate { "estimated " } else { "" },
                        num::px(liq_px, szd)
                    ),
                    pal().warn,
                )
                .whitespace_normal(),
            );
        }

        let submit_coin = coin.clone();
        let status = match (&note, blocked.is_empty()) {
            (Some((text, error, _)), _) => txt(text.clone(), if *error { pal().ask } else { pal().bid }),
            (None, false) => txt(blocked, blocked_color),
            (None, true) => div(),
        };
        let pct_bounds = self.pct_bounds.clone();
        let leverage_bounds = self.leverage_bounds.clone();
        let t = &self.ticket;
        let body = div()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(pair(
                segment("cross", "Cross", t.cross, pal().selected, pal().text, !only_isolated).when(!only_isolated, |s| {
                    s.on_click(cx.listener(|this, _, _, cx| {
                        this.ticket.set_margin_mode(true, &this.m);
                        cx.notify();
                    }))
                }),
                segment("isolated", "Isolated", !t.cross, pal().selected, pal().text, !only_isolated).when(!only_isolated, |s| {
                    s.on_click(cx.listener(|this, _, _, cx| {
                        this.ticket.set_margin_mode(false, &this.m);
                        cx.notify();
                    }))
                }),
            ))
            .child(pair(
                segment("limit", "Limit", !t.market, pal().selected, pal().text, true).on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.market = false;
                    cx.notify();
                })),
                segment("market", "Market", t.market, pal().selected, pal().text, true).on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.market = true;
                    cx.notify();
                })),
            ))
            .child(pair(
                segment("buy", "Buy / Long", is_buy, pal().bid, pal().on_fill, true).on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.is_buy = true;
                    cx.notify();
                })),
                segment("sell", "Sell / Short", !is_buy, pal().ask, pal().on_fill, true).on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.is_buy = false;
                    cx.notify();
                })),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(t.px.clone()))
                    .child(button("mid", "Mid", mid_enabled).w(px(80.)).when(mid_enabled, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            let mid = this.m.market().map_or(0, |m| m.mid());
                            if mid > 0 {
                                this.ticket.pick_price(mid, &this.m, cx);
                            }
                            cx.notify();
                        }))
                    }))
                    .child(txt("Price", pal().text).w(px(label_w))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(t.sz.clone()))
                    .child(
                        div()
                            .child(dropdown("size-unit", unit_label, 80.).on_click(cx.listener(|this, _, w, cx| this.toggle(Popup::SizeUnit, w, cx))))
                            .when(open == Some(Popup::SizeUnit), |d| {
                                d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children([(coin_unit_label.clone(), false), ("USDC".to_string(), true)].map(|(label, usd)| {
                                    menu_item(SharedString::from(format!("size-unit-{usd}")), label, usd == usd_unit).on_click(cx.listener(move |this, _, _, cx| {
                                        this.open = None;
                                        this.ticket.set_size_unit(usd, entry_ref, szd, cx);
                                        cx.notify();
                                    }))
                                }))))
                            }),
                    )
                    .child(txt("Size", pal().text).w(px(label_w))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(slider("pct", t.pct_slider as f32 / 100., format!("{}%", t.pct_slider), pct_bounds).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, cx| {
                            this.drag = Some(Drag::Pct);
                            this.drag_to(e.position, window.viewport_size(), cx);
                        }),
                    ))
                    .child(txt("% of max", pal().text).w(px(label_w))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_3()
                    .gap_y_1()
                    .child(checkbox("reduce-only", "Reduce only", t.reduce_only).on_click(cx.listener(|this, _, _, cx| {
                        this.ticket.reduce_only = !this.ticket.reduce_only;
                        cx.notify();
                    })))
                    .child(checkbox("tpsl-toggle", "TP/SL", t.tpsl).on_click(cx.listener(|this, _, _, cx| {
                        this.ticket.tpsl = !this.ticket.tpsl;
                        cx.notify();
                    })))
                    .when(t.tpsl, |d| {
                        d.child(
                            checkbox("tpsl-limit", "Limit TP/SL", t.tpsl_limit)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ticket.tpsl_limit = !this.ticket.tpsl_limit;
                                    cx.notify();
                                }))
                                .tooltip(tip("Checked: each leg rests a limit order at its trigger price once\ntriggered (no slippage, may not fill on a gap).\nUnchecked: each leg fires a market order.")),
                        )
                    }),
            )
            .children(legs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        slider("leverage", (t.leverage - 1) as f32 / (max_lev - 1).max(1) as f32, format!("{}x", t.leverage), leverage_bounds).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                                this.drag = Some(Drag::Leverage);
                                this.drag_to(e.position, window.viewport_size(), cx);
                            }),
                        ),
                    )
                    .child(txt("Leverage", pal().text).w(px(label_w))),
            )
            .child(
                div()
                    .id("submit")
                    .mt_1()
                    .h(px(34.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(if is_buy { pal().bid } else { pal().ask })
                    .text_color(pal().on_fill)
                    .child(if is_buy { "Buy / Long" } else { "Sell / Short" })
                    .when(submit_blocked, |d| d.opacity(0.45))
                    .when(!submit_blocked, |d| {
                        d.cursor_pointer().hover(|s| s.border_1().border_color(pal().text.opacity(0.6))).on_click(cx.listener(move |this, _, _, cx| {
                            this.submit_order(submission, &submit_coin, cx);
                        }))
                    }),
            )
            .child(div().h(px(38.)).flex_none().overflow_hidden().text_size(px(13.)).child(status.whitespace_normal()))
            .child(div().h(px(1.)).flex_none().bg(pal().border))
            .child(div().flex().flex_col().children(summary))
            .children(warnings);
        scroll_y("ticket", &self.panels.ticket_y, body).into_any_element()
    }
}
