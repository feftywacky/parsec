use super::input::{InputEvent, TextInput};
use super::theme::*;
use super::{Parsec, Popup};
use crate::model::{self, AGGREGATIONS, FILL_CAP, cost_basis, roe_bps, seconds_to_funding};
use crate::num::{self, SCALE, notional};
use crate::venue::now_ms;
use crate::venue::wire::{Fill, Order, OrderWire, Position, Status};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

pub struct Leg {
    pub px: Entity<TextInput>,
    pub pct: bool,
    pub sz: Entity<TextInput>,
    pub sz_coin: bool,
}

pub struct PanelUi {
    pub tpsl: Option<String>,
    pub tp: Leg,
    pub sl: Leg,
    pub limit: bool,
    pub confirm_close: Option<String>,
    pub confirm_all: bool,
    pub note: Option<(String, bool, u64)>,
    price: (String, usize),
    ladder: Rc<Cell<Bounds<Pixels>>>,
    table_x: [ScrollHandle; 7],
    panel_y: ScrollHandle,
    pub ticket_y: ScrollHandle,
}

impl PanelUi {
    pub fn new(cx: &mut Context<Parsec>) -> Self {
        let leg = |cx: &mut Context<Parsec>| {
            let px = cx.new(|cx| TextInput::new(cx, "", false));
            let sz = cx.new(|cx| TextInput::new(cx, "all", false));
            cx.subscribe(&px, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            cx.subscribe(&sz, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            Leg { px, pct: false, sz, sz_coin: false }
        };
        Self {
            tp: leg(cx),
            sl: leg(cx),
            tpsl: None,
            limit: false,
            confirm_close: None,
            confirm_all: false,
            note: None,
            price: (String::new(), 0),
            ladder: Rc::default(),
            table_x: Default::default(),
            panel_y: ScrollHandle::new(),
            ticket_y: ScrollHandle::new(),
        }
    }
}

pub fn order_type(o: &Order) -> &'static str {
    match (o.is_trigger, o.is_tp(), o.is_market_trigger()) {
        (false, ..) => "Limit",
        (true, true, true) => "Take Profit Market",
        (true, true, false) => "Take Profit Limit",
        (true, false, true) => "Stop Market",
        (true, false, false) => "Stop Limit",
    }
}

fn direction(o: &Order) -> &'static str {
    match (o.reduce_only, o.is_buy()) {
        (true, true) => "Close Short",
        (true, false) => "Close Long",
        (false, true) => "Open Long",
        (false, false) => "Open Short",
    }
}

fn order_size(o: &Order, szd: u8) -> String {
    if o.is_trigger && o.sz == 0 { "position".into() } else { num::qty(o.sz, szd) }
}

fn trigger_condition(o: &Order, szd: u8) -> (String, Rgba) {
    if !o.is_trigger || o.trigger_px <= 0 {
        return ("--".into(), pal().muted);
    }
    let above = !o.is_tp() == o.is_buy();
    (format!("Price {} {}", if above { "above" } else { "below" }, num::px(o.trigger_px, szd)), if o.is_tp() { pal().bid } else { pal().warn })
}

fn order_price(o: &Order, szd: u8) -> (String, Rgba) {
    if o.is_trigger && o.is_market_trigger() {
        ("Market".into(), pal().muted)
    } else if o.limit_px > 0 {
        (num::px(o.limit_px, szd), pal().text)
    } else {
        ("--".into(), pal().muted)
    }
}

fn fill_direction(f: &Fill) -> (&str, Rgba) {
    let name = if f.dir.starts_with("Liquidated") || f.dir.starts_with("Auto-Deleveraged") { "Liquidated" } else { f.dir.as_str() };
    let color = match name {
        "Close Long" | "Close Short" => pal().text,
        "Liquidated" => pal().warn,
        "Open Long" | "Short > Long" => pal().bid,
        "Open Short" | "Long > Short" => pal().ask,
        _ => signed(if f.side == "B" { 1 } else { -1 }),
    };
    (if name.is_empty() { if f.side == "B" { "Buy" } else { "Sell" } } else { name }, color)
}

fn cell(text: impl Into<SharedString>, color: Rgba, width: f32) -> AnyElement {
    div().w(px(width)).flex_none().overflow_hidden().whitespace_nowrap().text_color(color).child(text.into()).into_any_element()
}

fn dash(width: f32) -> AnyElement {
    cell("--", pal().muted, width)
}

const SIDE_BAR: f32 = 3.;
const ACTIONS_W: f32 = 104.;

fn market_cell(p: &Position, width: f32) -> AnyElement {
    let side = if p.szi > 0 { pal().bid } else { pal().ask };
    div()
        .w(px(width))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .bg(linear_gradient(90., linear_color_stop(side.opacity(0.2), 0.), linear_color_stop(side.opacity(0.), 1.)))
        .child(div().w(px(SIDE_BAR)).h_full().bg(side))
        .child(div().text_color(side).font_weight(FontWeight::SEMIBOLD).child(p.coin.clone()))
        .child(txt(format!("{}x", p.leverage.value), side))
        .child(txt(if p.leverage.is_cross() { "cross" } else { "isolated" }, pal().muted))
        .into_any_element()
}

fn row(cells: Vec<AnyElement>) -> Div {
    div().flex().items_center().h(px(22.)).gap(px(COLUMN_GAP)).border_b_1().border_color(pal().border.opacity(0.5)).children(cells)
}

fn header(cols: &[(&'static str, f32)]) -> Div {
    div()
        .flex()
        .h(px(22.))
        .flex_none()
        .gap(px(COLUMN_GAP))
        .items_center()
        .border_b_1()
        .border_color(pal().border)
        .text_color(pal().muted)
        .children(cols.iter().map(|(name, width)| cell(*name, pal().muted, *width)))
}

fn table(handle: &ScrollHandle, cols: &[(&'static str, f32)], mut list: UniformList) -> Div {
    list.style().restrict_scroll_to_axis = Some(true);
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(
            div().id("table-x").size_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(handle).child(
                div().w(px(columns_width(cols))).min_w_full().h_full().flex().flex_col().child(header(cols)).child(list.flex_1()),
            ),
        )
        .child(scroll_bar(handle, Axis::Horizontal))
}

fn empty(text: &'static str) -> AnyElement {
    txt(text, pal().muted).into_any_element()
}

fn sig_fig_step(px: i64, figures: i32) -> i64 {
    let mut step = 1i64;
    while step <= px / 10 {
        step *= 10;
    }
    for _ in 1..figures {
        if step > 1 {
            step /= 10;
        }
    }
    step
}

fn book_step(choice: usize, px: i64, szd: u8) -> i64 {
    let decimals_step = SCALE / 10i64.pow(6 - szd.min(6) as u32);
    let native = SCALE.min(sig_fig_step(px, 5).max(decimals_step));
    let (figures, mantissa) = AGGREGATIONS[choice];
    if figures <= 0 { native } else { native.max(sig_fig_step(px, figures as i32) * (mantissa.max(1) as i64)) }
}

fn step_label(step: i64) -> String {
    let mut decimals = 8;
    let mut rest = step;
    while decimals > 0 && rest % 10 == 0 {
        rest /= 10;
        decimals -= 1;
    }
    num::fixed(step, decimals, false)
}

impl Parsec {
    pub fn instrument_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let strip = div().flex().flex_none().flex_wrap().items_center().min_h(px(52.)).py(px(5.)).px_3().gap_x(px(28.)).gap_y(px(4.)).bg(pal().bg).border_1().border_color(pal().canvas);
        if self.m.universe.is_empty() {
            return strip.child(txt("loading markets...", pal().muted));
        }
        let coin = self.m.coin.clone();
        let picker = div()
            .child(dropdown("coin", coin.clone(), 150.).on_click(cx.listener(|this, _, window, cx| this.toggle(Popup::Coin, window, cx))))
            .when(self.open == Some(Popup::Coin), |d| d.child(self.coin_popup(None, cx)));
        let Some(market) = self.m.market().filter(|m| m.ctx_clock.age_ms().is_some()) else {
            return strip.child(picker).child(txt("waiting for market data...", pal().muted));
        };
        let ctx = market.ctx;
        let szd = self.m.sz_decimals(&coin);
        let price = num::px(ctx.mark_px, szd);
        if self.panels.price.0 != coin || price.len() > self.panels.price.1 {
            self.panels.price = (coin.clone(), price.len());
        }
        let sample: String = "0".repeat(self.panels.price.1.max(1));
        let price_w = text_width(window, &sample, 20.) + 4.;
        let sample_w = text_width(window, &sample, 14.);
        let metric = |label: &'static str, widest: &str, value: String, color: Rgba| {
            let width = text_width(window, label, 14.).max(text_width(window, widest, 14.).max(sample_w));
            div().flex().flex_col().child(txt(label, pal().muted)).child(slot(value, color, width, false))
        };
        let change = if ctx.prev_day_px > 0 { num::change(ctx.prev_day_px, ctx.mark_px) } else { 0 };
        let funding_s = seconds_to_funding(now_ms());
        strip
            .child(picker)
            .child(
                div()
                    .id("mark")
                    .text_size(px(20.))
                    .child(slot(price, pal().text, price_w, false))
                    .tooltip(tip("Mark price: what margin, P&L and liquidations are measured against.")),
            )
            .child(metric("Oracle", "", num::px(ctx.oracle_px, szd), pal().text))
            .child(metric("24h Change", "-000.00%", num::pct(change, 2), if change < 0 { pal().ask } else { pal().bid }))
            .child(metric("24h Volume", "$00,000,000,000.00", num::usd(ctx.day_ntl_vlm), pal().text))
            .child(metric("Open Interest", "$00,000,000,000.00", num::usd(notional(ctx.mark_px, ctx.open_interest)), pal().text))
            .child(
                div().flex().flex_col().child(txt("Funding / Countdown", pal().muted)).child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(slot(num::pct(ctx.funding, 4), if ctx.funding < 0 { pal().ask } else { pal().bid }, text_width(window, "-0.0000%", 14.), false))
                        .child(slot(num::clock(funding_s), if funding_s <= 60 { pal().warn } else { pal().text }, text_width(window, "00:00:00", 14.), false)),
                ),
            )
    }

    pub fn coin_popup(&mut self, pane: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = self.coin_search.read(cx).text().to_lowercase();
        let selected = pane.map_or_else(|| self.m.coin.clone(), |k| self.pane_coin(k));
        let items: Vec<String> = self
            .m
            .universe
            .iter()
            .filter(|a| (!a.is_delisted || a.name == selected) && a.name.to_lowercase().contains(&filter))
            .map(|a| a.name.clone())
            .collect();
        popup(
            div()
                .w(px(200.))
                .flex()
                .flex_col()
                .gap_1()
                .on_mouse_down_out(Self::dismiss(cx))
                .child(self.coin_search.clone())
                .child(
                    div().id("coin-list").max_h(px(360.)).overflow_y_scroll().flex().flex_col().children(if items.is_empty() {
                        vec![txt("No matching markets", pal().muted).into_any_element()]
                    } else {
                        items
                            .into_iter()
                            .map(|name| {
                                let pick = name.clone();
                                menu_item(SharedString::from(format!("coin-{name}")), name.clone(), name == selected)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open = None;
                                        match pane {
                                            Some(k) => this.pick_pane_coin(k, &pick),
                                            None => this.m.select(&pick),
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            })
                            .collect()
                    }),
                ),
        )
    }

    pub fn book(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let coin = self.m.coin.clone();
        let szd = self.m.sz_decimals(&coin);
        let Some(market) = self.m.market().filter(|m| !m.bids.is_empty() || !m.asks.is_empty() || m.bid.is_some()) else {
            return empty("waiting for market data...");
        };
        let (bids, asks) = market.display_book();
        let mid = match (bids.first(), asks.first()) {
            (Some(b), Some(a)) => b.px + (a.px - b.px) / 2,
            _ => 0,
        };
        let reference = if mid > 0 { mid } else { bids.first().or(asks.first()).map_or(market.ctx.mark_px, |l| l.px) };
        let step = book_step(self.m.aggregation, reference, szd);
        let usd = self.book_usd;
        let unit = if usd { "USDC".to_string() } else { coin.clone() };
        let ladder_h = f32::from(self.panels.ladder.get().size.height);
        let rows = if ladder_h > 0. { ((ladder_h - 40.) / 46.) as usize } else { 10 }.clamp(3, 20);
        let take = |levels: &[crate::venue::wire::Level]| -> Vec<(i64, i64, i64)> {
            let mut running = 0;
            levels.iter().take(rows).map(|l| {
                running += l.sz;
                (l.px, l.sz, running)
            }).collect()
        };
        let (asks, bids) = (take(&asks), take(&bids));
        let max_cum = asks.last().map_or(0, |r| r.2).max(bids.last().map_or(0, |r| r.2)).max(1);
        let ask_edge = asks.last().map_or(reference / step * step + step, |r| r.0);
        let bid_edge = bids.last().map_or(reference / step * step, |r| r.0);
        let columns = |sample: &str| text_width(window, &num::px(ask_edge, szd), 14.) + 2. * text_width(window, sample, 14.) + 24.;
        let cents = columns("$00,000,000.00") <= width;
        let money = |v: i64| {
            let text = num::usd(v);
            if cents { text } else { text.split('.').next().unwrap_or_default().to_string() }
        };
        let level_row = |i: usize, (px_v, sz, cum): (i64, i64, i64), is_ask: bool, cx: &mut Context<Self>| {
            let fraction = cum as f32 / max_cum as f32;
            let (size, total) = if usd { (money(notional(px_v, sz)), money(notional(px_v, cum))) } else { (num::qty(sz, szd), num::qty(cum, szd)) };
            div()
                .id(SharedString::from(format!("{}{i}", if is_ask { "a" } else { "b" })))
                .relative()
                .flex()
                .items_center()
                .h(px(23.))
                .px_1()
                .cursor_pointer()
                .hover(|s| s.bg(pal().hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ticket.pick_price(px_v, &this.m, cx);
                    cx.notify();
                }))
                .when(sz > 0, |d| {
                    d.child(div().absolute().right_0().top_0().bottom(px(1.)).w(relative(fraction)).bg(if is_ask { pal().ask_soft } else { pal().bid_soft }))
                })
                .child(div().flex_1().text_color(if sz <= 0 { pal().muted } else if is_ask { pal().ask } else { pal().bid }).child(num::px(px_v, szd)))
                .child(div().w(relative(0.36)).flex_none().whitespace_nowrap().flex().justify_end().child(if sz > 0 { size } else { String::new() }))
                .child(div().w(relative(0.39)).flex_none().whitespace_nowrap().flex().justify_end().text_color(pal().muted).child(if sz > 0 { total } else { String::new() }))
        };
        let ask_rows: Vec<_> = (0..rows)
            .rev()
            .map(|i| level_row(i, asks.get(i).copied().unwrap_or_else(|| (ask_edge + step * (i + 1 - asks.len()) as i64, 0, 0)), true, cx))
            .collect();
        let bid_rows: Vec<_> = (0..rows)
            .map(|i| level_row(i, bids.get(i).copied().unwrap_or_else(|| (bid_edge - step * (i + 1 - bids.len()) as i64, 0, 0)), false, cx))
            .collect();
        let (best_bid, best_ask) = (bids.first().map_or(0, |r| r.0), asks.first().map_or(0, |r| r.0));
        let spread_row = if best_bid > 0 && best_ask > 0 {
            let spread = (best_ask - best_bid).max(0);
            let mid = best_bid + (best_ask - best_bid) / 2;
            div()
                .flex()
                .px_1()
                .child(div().flex_1().child(num::px(mid, szd)))
                .child(txt("Spread", pal().muted).flex_1())
                .child(txt(num::px(spread, szd), pal().muted).flex_1())
                .child(div().flex_1().flex().justify_end().text_color(pal().muted).child(num::pct(num::change(mid, mid + spread), 3)))
        } else {
            div().px_1().child(txt("spread unavailable", pal().muted))
        };
        let open = self.open;
        let choices: Vec<(usize, i64)> = {
            let mut previous = 0;
            (0..AGGREGATIONS.len())
                .filter_map(|i| {
                    let option = book_step(i, reference, szd);
                    (option > previous).then(|| {
                        previous = option;
                        (i, option)
                    })
                })
                .collect()
        };
        let ladder = self.panels.ladder.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .child(dropdown("step", step_label(step), 110.).on_click(cx.listener(|this, _, w, cx| this.toggle(Popup::Step, w, cx))))
                            .when(open == Some(Popup::Step), |d| {
                                d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children(choices.into_iter().map(|(i, option)| {
                                    menu_item(SharedString::from(format!("step{i}")), step_label(option), option == step).on_click(cx.listener(move |this, _, _, cx| {
                                        this.open = None;
                                        this.m.set_aggregation(i);
                                        cx.notify();
                                    }))
                                }))))
                            }),
                    )
                    .child(
                        div()
                            .child(dropdown("book-unit", unit.clone(), 80.).on_click(cx.listener(|this, _, w, cx| this.toggle(Popup::BookUnit, w, cx))))
                            .when(open == Some(Popup::BookUnit), |d| {
                                d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children([("USDC".to_string(), true), (coin.clone(), false)].into_iter().map(|(label, in_usd)| {
                                    menu_item(SharedString::from(format!("unit-{in_usd}")), label, in_usd == usd).on_click(cx.listener(move |this, _, _, cx| {
                                        this.open = None;
                                        this.book_usd = in_usd;
                                        cx.notify();
                                    }))
                                }))))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .px_1()
                    .text_color(pal().muted)
                    .border_b_1()
                    .border_color(pal().border)
                    .child(div().flex_1().child("Price"))
                    .child(div().w(relative(0.36)).flex_none().whitespace_nowrap().flex().justify_end().child(format!("Size ({unit})")))
                    .child(div().w(relative(0.39)).flex_none().whitespace_nowrap().flex().justify_end().child(format!("Total ({unit})"))),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(canvas(move |b, _, _| ladder.set(b), |_, _, _, _| {}).absolute().size_full())
                    .children(ask_rows)
                    .child(div().py_1().my_1().border_t_1().border_b_1().border_color(pal().border).child(spread_row))
                    .children(bid_rows),
            )
            .into_any_element()
    }

    pub fn trades(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let n = self.m.market().map_or(0, |m| m.trades.len());
        if n == 0 {
            return empty(if self.m.market().is_some() { "no trades yet" } else { "waiting for market data..." });
        }
        let cols = fit_columns(width, [("Price", 110., 80.), ("Size", 100., 80.), ("Time", 80., 60.)]);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header(&cols))
            .child(
                uniform_list(
                    "trades",
                    n,
                    cx.processor(move |this, range: Range<usize>, _, _| {
                        let szd = this.m.sz_decimals(&this.m.coin);
                        let Some(market) = this.m.market() else { return Vec::new() };
                        range
                            .filter_map(|i| market.trades.iter().rev().nth(i))
                            .map(|t| {
                                row(vec![
                                    cell(num::px(t.px, szd), signed(if t.buy { 1 } else { -1 }), cols[0].1),
                                    cell(num::qty(t.sz, szd), pal().muted, cols[1].1),
                                    cell(num::time_of_day(t.time), pal().muted, cols[2].1),
                                ])
                            })
                            .collect()
                    }),
                )
                .flex_1(),
            )
            .into_any_element()
    }

    fn row_mark(&self, p: &Position) -> (i64, bool) {
        let live = self.m.live_mark(&p.coin);
        if live > 0 {
            return (live, true);
        }
        let size = p.szi.abs();
        if size > 0 && p.position_value != 0 { (num::mul_div(p.position_value.abs(), SCALE, size), false) } else { (0, false) }
    }

    fn row_pnl(&self, p: &Position) -> (i64, i64) {
        let (mark, live) = self.row_mark(p);
        if live && p.entry_px > 0 {
            let pnl = notional(mark - p.entry_px, p.szi);
            return (pnl, roe_bps(pnl, p));
        }
        (p.unrealized_pnl, p.return_on_equity / 10_000)
    }

    pub fn note(&mut self, text: String, error: bool) {
        self.m.notice(if error { 2 } else { 0 }, text.clone());
        self.panels.note = Some((text, error, now_ms()));
    }

    pub fn close_position(&mut self, coin: &str) {
        let Some(p) = self.m.position(coin).cloned() else { return };
        let szd = self.m.sz_decimals(coin);
        let (mark, _) = self.row_mark(&p);
        let sz = num::round_sz(p.szi.abs(), szd);
        if mark <= 0 || sz <= 0 {
            let reason = if mark <= 0 { "no mark price for this coin yet" } else { "position rounds to zero size" };
            return self.note(format!("Close not sent: {reason}"), true);
        }
        let Some((asset, _)) = self.m.asset(coin) else { return };
        let is_buy = p.szi < 0;
        let order = OrderWire::limit(asset, is_buy, num::marketable_px(mark, is_buy, szd), sz, true, "Ioc");
        let sent = self.m.place(coin, vec![order], "na");
        self.note(format!("{}close {} {coin} at market", if sent { "Sent: " } else { "Not sent: " }, num::qty(sz, szd)), !sent);
    }

    pub fn positions_tab(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let positions: Vec<Position> = self.m.positions().cloned().collect();
        let (unrealized, margin, cost) = positions.iter().fold((0, 0, 0), |(u, m, c), p| (u + self.row_pnl(p).0, m + p.margin_used, c + cost_basis(p)));
        let realized = self.m.realized_total();
        let funding = self.m.funding_total();
        let settled = realized.pnl + funding;
        let slot_w = text_width(window, "-$000,000.00", 14.);
        let realized_tip = format!(
            "Cash settled over the history held here: everything except open marks.\n\nClosed P&L {} over {} fills\nFees {}\nFunding {}\nTotal {}\n\nFills reach back through the venue's most recent {FILL_CAP}, funding through the\nlast 30 days, so the two can cover different windows. The Funding column\nbelow is the venue's own figure since each position opened and will not\ntie out against the funding line here.",
            num::usd_fine(realized.pnl + realized.fees),
            realized.fills,
            num::usd_fine(-realized.fees),
            num::usd_fine(funding),
            num::usd_fine(settled)
        );
        let summary = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(22.))
            .gap_y(px(2.))
            .child(stat("Unrealized", num::usd(unrealized), signed(unrealized), slot_w))
            .child(div().id("realized").child(stat("Realized", num::usd_fine(settled), signed(settled), slot_w)).tooltip(tip(realized_tip)))
            .child(stat("of it funding", num::usd_fine(funding), signed(funding), slot_w))
            .child(stat("Margin used", num::usd(margin), pal().text, slot_w))
            .child(div().id("cost").child(stat("Cost basis", num::usd(cost), pal().text, slot_w)).tooltip(tip("Entry value over leverage, summed over the open positions: the margin\nHyperliquid counts them as opened with. Unlike margin used it does not\nmove with the mark.")))
            .when(!positions.is_empty(), |d| {
                d.child(button("close-all", "Close All", true).on_click(cx.listener(|this, _, _, cx| {
                    this.panels.confirm_all = true;
                    cx.notify();
                })))
            });
        let cols = fit_columns(width - ACTIONS_W - COLUMN_GAP, [
            ("Market", 170., 136.),
            ("Size", 150., 110.),
            ("Position Value", 120., 92.),
            ("Entry Price", 95., 78.),
            ("Mark Price", 95., 78.),
            ("PnL (ROE %)", 180., 158.),
            ("Realized PnL", 105., 84.),
            ("Liq. Price", 115., 84.),
            ("Margin", 105., 82.),
            ("Cost", 105., 82.),
            ("Funding", 95., 78.),
        ]);
        let help = |name: &str| match name {
            "PnL (ROE %)" => Some("Unrealized, at the venue's mark price. ROE is that P&L over the Cost\ncolumn, as Hyperliquid computes it."),
            "Realized PnL" => Some("Closed P&L net of fees since this position opened, from the fill\nhistory held here. Not lifetime."),
            "Liq. Price" => Some("The venue's liquidation price, or this client's own estimate (marked\n'est') until the venue publishes one."),
            "Margin" => Some("The venue's margin at the current mark, so it moves with the price. On an\nisolated position it also includes open P&L and any margin added."),
            "Cost" => Some("Entry price x size / leverage: the margin Hyperliquid counts the\nposition as opened with, and the base of its ROE. Like Hyperliquid, it\nfollows the current leverage setting and leaves out margin added later."),
            "Funding" => Some("Funding settled on this position since it opened, as P&L: positive is\nfunding received, negative is funding paid."),
            _ => None,
        };
        let note = self.panels.note.clone().filter(|(_, _, at)| now_ms() - at <= 6_000);
        let body = if positions.is_empty() {
            empty("No open positions.")
        } else {
            let head = div().flex().h(px(22.)).flex_none().gap(px(COLUMN_GAP)).items_center().border_b_1().border_color(pal().border).children(cols.iter().enumerate().map(|(i, (name, width))| {
                let c = div().id(*name).w(px(*width)).flex_none().text_color(pal().muted).when(i == 0, |d| d.pl(px(SIDE_BAR + 6.))).child(*name);
                match help(name) {
                    Some(text) => c.tooltip(tip(text)).into_any_element(),
                    None => c.into_any_element(),
                }
            }));
            let rows: Vec<AnyElement> = positions.iter().map(|p| self.position_row(p, &cols)).collect();
            let actions: Vec<AnyElement> = positions.iter().map(|p| self.position_actions(p, cx)).collect();
            let x = &self.panels.table_x[0];
            let columns = div()
                .relative()
                .min_w_0()
                .w(px(columns_width(&cols)))
                .child(
                    div().id("positions-x").w_full().pb(px(6.)).overflow_x_scroll().restrict_scroll_to_axis().track_scroll(x).child(
                        div().w(px(columns_width(&cols))).flex().flex_col().child(head).children(rows),
                    ),
                )
                .child(scroll_bar(x, Axis::Horizontal));
            let pinned = div().w(px(COLUMN_GAP + ACTIONS_W)).flex_none().flex().flex_col().child(div().h(px(22.)).border_b_1().border_color(pal().border)).children(actions);
            scroll_y("positions", &self.panels.panel_y, div().flex().items_start().child(columns).child(pinned)).into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(summary)
            .child(div().flex_1().min_h_0().child(body))
            .children(note.map(|(text, error, _)| txt(text, if error { pal().ask } else { pal().bid })))
            .into_any_element()
    }

    fn position_row(&self, p: &Position, cols: &[(&'static str, f32)]) -> AnyElement {
        let w = |i: usize| cols[i].1;
        let szd = self.m.sz_decimals(&p.coin);
        let (mark, live) = self.row_mark(p);
        let (pnl, roe_bps) = self.row_pnl(p);
        let realized = self.m.realized(&p.coin, p.szi);
        let (liq, estimate) = self.m.liquidation(p);
        let coin = p.coin.clone();
        let realized_cell = if realized.fills > 0 {
            div()
                .id("realized-cell")
                .w(px(w(6)))
                .flex_none()
                .text_color(signed(realized.pnl))
                .child(num::usd_fine(realized.pnl))
                .tooltip(tip(format!(
                    "Closed P&L net of fees since this position opened (from flat, or by flipping\nside): {} in fees over {} fills. Until any size is closed this is just the\nfees paid to open it. Trading only; funding is the column to the right.{}",
                    num::usd_fine(realized.fees),
                    realized.fills,
                    if realized.complete { "" } else { "\n\nPartial: the fill that opened this position is older than the fill\nhistory held here, so earlier closes are missing." }
                )))
                .into_any_element()
        } else {
            dash(w(6))
        };
        let mark_cell = if mark <= 0 {
            dash(w(4))
        } else if live {
            cell(num::px(mark, szd), pal().text, w(4))
        } else {
            div().id("mark-cell").w(px(w(4))).flex_none().text_color(pal().muted).child(num::px(mark, szd)).tooltip(tip("From the venue's position value: only the selected instrument has a\nlive mark feed.")).into_any_element()
        };
        let liq_cell = if liq > 0 {
            div().w(px(w(7))).flex_none().flex().gap_1().child(txt(num::px(liq, szd), pal().warn)).when(estimate, |d| d.child(txt("est", pal().muted))).into_any_element()
        } else {
            div().id("liq-cell").w(px(w(7))).flex_none().text_color(pal().muted).child("--").tooltip(tip("The venue has not published a liquidation price for this position,\nand there is not enough account state yet to estimate one.")).into_any_element()
        };
        row(vec![
            market_cell(p, w(0)),
            cell(format!("{} {}", num::qty(p.szi, szd), p.coin), signed(p.szi), w(1)),
            cell(num::usd(p.position_value), pal().text, w(2)),
            cell(num::px(p.entry_px, szd), pal().text, w(3)),
            mark_cell,
            cell(format!("{} ({})", num::usd(pnl), num::pct(roe_bps * (SCALE / 10_000), 2)), signed(pnl), w(5)),
            realized_cell,
            liq_cell,
            cell(num::usd(p.margin_used), pal().text, w(8)),
            cell(num::usd(cost_basis(p)), pal().text, w(9)),
            cell(num::usd_fine(-p.cum_funding.since_open), signed(-p.cum_funding.since_open), w(10)),
        ])
        .id(SharedString::from(format!("pos-{coin}")))
        .into_any_element()
    }

    fn position_actions(&self, p: &Position, cx: &mut Context<Self>) -> AnyElement {
        let coin = p.coin.clone();
        let (close_coin, tpsl_coin) = (coin.clone(), coin.clone());
        div()
            .h(px(22.))
            .flex()
            .items_center()
            .justify_end()
            .gap_1()
            .border_b_1()
            .border_color(pal().border.opacity(0.5))
            .child(small_button(SharedString::from(format!("close-{coin}")), "Close").on_click(cx.listener(move |this, _, _, cx| {
                this.panels.confirm_close = Some(close_coin.clone());
                cx.notify();
            })))
            .child(small_button(SharedString::from(format!("tpsl-{coin}")), "TP/SL").on_click(cx.listener(move |this, _, window, cx| {
                if this.panels.tpsl.as_deref() != Some(&tpsl_coin) {
                    for leg in [&this.panels.tp, &this.panels.sl] {
                        leg.px.update(cx, |i, cx| i.clear(cx));
                        leg.sz.update(cx, |i, cx| i.clear(cx));
                    }
                    (this.panels.tp.pct, this.panels.tp.sz_coin, this.panels.sl.pct, this.panels.sl.sz_coin) = (false, false, false, false);
                }
                this.panels.tpsl = Some(tpsl_coin.clone());
                window.focus(&this.panels.tp.px.focus_handle(cx), cx);
                cx.notify();
            })))
            .into_any_element()
    }

    pub fn open_orders(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let n = self.m.open_orders.len();
        let cols = fit_columns(width, [("Market", 90., 70.), ("Order ID", 110., 102.), ("Type", 140., 130.), ("Direction", 95., 85.), ("Price", 95., 80.), ("Trigger Condition", 170., 135.), ("Size", 95., 80.), ("Orig Size", 95., 80.), ("Reduce Only", 90., 86.), ("", 70., 70.)]);
        let body = if n == 0 {
            empty("No resting orders.")
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(table(
                    &self.panels.table_x[1],
                    &cols,
                    uniform_list(
                        "open-orders",
                        n,
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|i| this.m.open_orders.get(i).cloned())
                                .map(|o| {
                                    let szd = this.m.sz_decimals(&o.coin);
                                    let (price, price_color) = order_price(&o, szd);
                                    let (trigger, trigger_color) = trigger_condition(&o, szd);
                                    let target = o.clone();
                                    row(vec![
                                        cell(o.coin.clone(), pal().text, cols[0].1),
                                        cell(o.oid.to_string(), pal().text, cols[1].1),
                                        cell(order_type(&o), pal().text, cols[2].1),
                                        cell(direction(&o), signed(if o.is_buy() { 1 } else { -1 }), cols[3].1),
                                        cell(price, price_color, cols[4].1),
                                        cell(trigger, trigger_color, cols[5].1),
                                        cell(order_size(&o, szd), pal().text, cols[6].1),
                                        if o.orig_sz > 0 { cell(num::qty(o.orig_sz, szd), pal().text, cols[7].1) } else { dash(cols[7].1) },
                                        if o.reduce_only { cell("Yes", pal().text, cols[8].1) } else { dash(cols[8].1) },
                                        small_button(SharedString::from(format!("cancel-{}", o.oid)), "Cancel")
                                            .on_click(cx.listener(move |this, _, _, _| this.m.cancel(&target)))
                                            .into_any_element(),
                                    ])
                                })
                                .collect()
                        }),
                    ),
                ))
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child(button("cancel-all", "Cancel All", n > 0).when(n > 0, |b| b.on_click(cx.listener(|this, _, _, _| this.m.cancel_all())))))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    pub fn balances(&mut self) -> AnyElement {
        let Some(marks) = self.m.marks() else { return empty("No account data yet.") };
        let line = |label: &'static str, value: i64, help: Option<&'static str>| {
            let d = div().id(label).flex().child(txt(label, pal().muted).w(px(230.))).child(slot(num::usd(value), pal().text, 150., true));
            match help {
                Some(text) => d.tooltip(tip(text)).into_any_element(),
                None => d.into_any_element(),
            }
        };
        let mut lines = Vec::new();
        if let Some((total, hold)) = self.m.spot {
            lines.push(line("Total balance (USDC)", total, None));
            lines.push(line("Available balance", (total - hold).max(0), None));
            lines.push(div().h(px(6.)).into_any_element());
        }
        lines.push(line("Account value", marks.account_value, None));
        lines.push(line("Total margin used", marks.total_margin_used, None));
        lines.push(line("Total notional position", marks.total_ntl_pos, None));
        lines.push(line("Withdrawable", marks.withdrawable, None));
        let available = self.m.free_collateral(marks.withdrawable);
        lines.push(line("Available margin", available, Some("What can back a new position at the current price. Unrealized profit on open\npositions counts here, so this moves with every tick.")));
        let has_positions = self.m.positions().next().is_some();
        if has_positions {
            lines.push(line("USDC available (cash)", self.m.cash_collateral(available), Some("Available margin without open profit and loss: idle USDC, plus equity\nvalued at entry, minus margin already posted. Sizing off this never sizes\noff a paper gain.")));
        }
        lines.push(line("Cross maintenance margin", marks.cross_maintenance, None));
        if available <= 0 && has_positions {
            let cushion = marks.cross_account_value - marks.cross_maintenance;
            lines.push(if cushion > 0 {
                txt(format!("No free collateral: open positions are using it all. {} above the maintenance requirement.", num::usd(cushion)), pal().muted).whitespace_normal().into_any_element()
            } else {
                txt(format!("Equity is {} below the maintenance requirement: the position is at risk of liquidation.", num::usd(-cushion)), pal().ask).whitespace_normal().into_any_element()
            });
        }
        scroll_y("balances", &self.panels.panel_y, div().flex().flex_col().gap_0p5().children(lines)).into_any_element()
    }

    pub fn fills_tab(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let n = self.m.fills.len();
        if n == 0 {
            return empty("No trades yet.");
        }
        let realized = self.m.realized_total();
        let cols = fit_columns(width, [("Time", 170., 150.), ("Market", 80., 70.), ("Direction", 110., 95.), ("Price", 95., 80.), ("Size", 140., 110.), ("Trade Value", 110., 92.), ("Fee", 95., 80.), ("Closed PnL", 110., 92.)]);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(22.))
                    .child(stat("Realized", num::usd_fine(realized.pnl), signed(realized.pnl), 110.))
                    .child(stat("Fees", num::usd_fine(realized.fees), pal().text, 110.))
                    .child(txt(format!("{} fills", realized.fills), pal().muted)),
            )
            .child(table(
                &self.panels.table_x[3],
                &cols,
                uniform_list(
                    "fills",
                    n,
                    cx.processor(move |this, range: Range<usize>, _, _| {
                        let len = this.m.fills.len();
                        range
                            .filter_map(|i| this.m.fills.get(len.checked_sub(i + 1)?).cloned())
                            .map(|f| {
                                let szd = this.m.sz_decimals(&f.coin);
                                let (dir, dir_color) = fill_direction(&f);
                                let closes = f.closed_pnl != 0 || f.dir == "Close Long" || f.dir == "Close Short";
                                row(vec![
                                    cell(num::date_time(f.time), pal().text, cols[0].1),
                                    cell(f.coin.clone(), pal().text, cols[1].1),
                                    div()
                                        .id(SharedString::from(format!("dir-{}", f.tid)))
                                        .w(px(cols[2].1))
                                        .flex_none()
                                        .text_color(dir_color)
                                        .child(dir.to_string())
                                        .tooltip(tip(format!("{}  |  order {}  |  trade {}", if f.crossed { "Taker" } else { "Maker" }, f.oid, f.tid)))
                                        .into_any_element(),
                                    cell(num::px(f.px, szd), pal().text, cols[3].1),
                                    cell(format!("{} {}", num::qty(f.sz, szd), f.coin), pal().text, cols[4].1),
                                    cell(num::usd(notional(f.px, f.sz)), pal().text, cols[5].1),
                                    cell(num::usd_fine(f.fee), pal().text, cols[6].1),
                                    if closes {
                                        div()
                                            .id(SharedString::from(format!("pnl-{}", f.tid)))
                                            .w(px(cols[7].1))
                                            .flex_none()
                                            .text_color(signed(f.closed_pnl))
                                            .child(num::usd_fine(f.closed_pnl))
                                            .tooltip(tip(format!("Before this fill's fee. Net: {}", num::usd_fine(f.closed_pnl - f.fee))))
                                            .into_any_element()
                                    } else {
                                        dash(cols[7].1)
                                    },
                                ])
                            })
                            .collect()
                    }),
                ),
            ))
            .into_any_element()
    }

    pub fn funding_tab(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let net = self.m.funding_total();
        let mut summary = div().flex().flex_wrap().gap_x(px(22.));
        if let Some(market) = self.m.market() {
            let rate = market.ctx.funding;
            let seconds = seconds_to_funding(now_ms());
            summary = summary
                .child(stat("Current rate", num::pct(rate, 4), signed(rate), 70.))
                .child(stat("Next in", num::clock(seconds), if seconds <= 60 { pal().warn } else { pal().text }, 70.));
        }
        summary = summary.child(stat("Net paid/received", num::usd_fine(net), signed(net), 110.));
        let n = self.m.funding.len();
        let cols = fit_columns(width, [("Time", 170., 150.), ("Market", 80., 70.), ("Size", 140., 110.), ("Side", 60., 50.), ("Payment", 110., 90.), ("Rate", 90., 75.)]);
        let body = if n == 0 {
            empty("No funding payments in the last 30 days.")
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(table(
                    &self.panels.table_x[4],
                    &cols,
                    uniform_list(
                        "funding",
                        n,
                        cx.processor(move |this, range: Range<usize>, _, _| {
                            let len = this.m.funding.len();
                            range
                                .filter_map(|i| this.m.funding.get(len.checked_sub(i + 1)?))
                                .map(|f| {
                                    let szd = this.m.sz_decimals(&f.coin);
                                    row(vec![
                                        cell(num::date_time(f.time), pal().text, cols[0].1),
                                        cell(f.coin.clone(), pal().text, cols[1].1),
                                        cell(format!("{} {}", num::qty(f.szi.abs(), szd), f.coin), pal().text, cols[2].1),
                                        cell(if f.szi >= 0 { "Long" } else { "Short" }, signed(f.szi), cols[3].1),
                                        cell(num::usd_fine(f.usdc), signed(f.usdc), cols[4].1),
                                        cell(num::pct(f.funding_rate, 4), pal().text, cols[5].1),
                                    ])
                                })
                                .collect()
                        }),
                    ),
                ))
                .into_any_element()
        };
        div().size_full().flex().flex_col().gap_1().child(summary).child(div().flex_1().min_h_0().child(body)).into_any_element()
    }

    pub fn history_tab(&mut self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let n = self.m.history.len();
        if n == 0 {
            return empty("No finished orders yet.");
        }
        let cols = fit_columns(width, [("Time", 170., 150.), ("Type", 140., 130.), ("Market", 80., 60.), ("Direction", 95., 85.), ("Size", 90., 80.), ("Filled", 90., 80.), ("Price", 95., 80.), ("Reduce Only", 90., 86.), ("Trigger Condition", 170., 135.), ("Status", 115., 110.), ("Order ID", 110., 102.)]);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(table(
                &self.panels.table_x[5],
                &cols,
                uniform_list(
                    "history",
                    n,
                    cx.processor(move |this, range: Range<usize>, _, _| {
                        let len = this.m.history.len();
                        range
                            .filter_map(|i| this.m.history.get(len.checked_sub(i + 1)?))
                            .enumerate()
                            .map(|(k, o)| {
                                let szd = this.m.sz_decimals(&o.coin);
                                let size = if o.orig_sz > 0 { o.orig_sz } else { o.sz };
                                let filled = if o.orig_sz >= o.sz { o.orig_sz - o.sz } else { 0 };
                                let (price, price_color) = order_price(o, szd);
                                let (trigger, trigger_color) = trigger_condition(o, szd);
                                let status = match o.status {
                                    Status::Unknown => "Unknown",
                                    Status::Open => "Open",
                                    Status::Filled => "Filled",
                                    Status::Canceled => "Canceled",
                                    Status::Triggered => "Triggered",
                                    Status::Rejected => "Rejected",
                                    Status::MarginCanceled => "Margin Canceled",
                                };
                                let bad = matches!(o.status, Status::Rejected | Status::MarginCanceled);
                                let status_cell = div().id(("status", k)).w(px(cols[9].1)).flex_none().text_color(if bad { pal().ask } else { pal().text }).child(status);
                                row(vec![
                                    cell(num::date_time(o.timestamp), pal().text, cols[0].1),
                                    cell(order_type(o), pal().text, cols[1].1),
                                    cell(o.coin.clone(), pal().text, cols[2].1),
                                    cell(direction(o), signed(if o.is_buy() { 1 } else { -1 }), cols[3].1),
                                    if size > 0 { cell(num::qty(size, szd), pal().text, cols[4].1) } else { dash(cols[4].1) },
                                    if filled > 0 { cell(num::qty(filled, szd), pal().text, cols[5].1) } else { dash(cols[5].1) },
                                    cell(price, price_color, cols[6].1),
                                    if o.reduce_only { cell("Yes", pal().text, cols[7].1) } else { dash(cols[7].1) },
                                    cell(trigger, trigger_color, cols[8].1),
                                    if o.err.is_empty() { status_cell.into_any_element() } else { status_cell.tooltip(tip(o.err.clone())).into_any_element() },
                                    if o.oid != 0 { cell(o.oid.to_string(), pal().text, cols[10].1) } else { dash(cols[10].1) },
                                ])
                            })
                            .collect()
                    }),
                ),
            ))
            .into_any_element()
    }

    pub fn status_tab(&mut self) -> AnyElement {
        let millis = |ms: u64| format!("{} ms", num::count(ms as i64));
        let widths = [150., 130., 80., 100., 100., 90.];
        let line = |cells: [(String, Rgba); 6], dot_color: Option<Rgba>| {
            div().flex().h(px(22.)).items_center().border_b_1().border_color(pal().border.opacity(0.5)).children(cells.into_iter().enumerate().map(|(i, (text, color))| {
                let c = div().w(px(widths[i])).flex_none().flex().gap_1p5().items_center().text_color(color);
                let c = if i >= 2 { c.justify_end() } else { c };
                c.when(i == 1 && dot_color.is_some(), |c| c.child(dot(dot_color.unwrap_or(pal().muted)))).child(text)
            }))
        };
        let none = || (String::new(), pal().muted);
        let mut rows = vec![line(
            [
                (if self.m.mainnet { "Mainnet" } else { "Testnet" }.into(), if self.m.mainnet { pal().text } else { pal().warn }),
                none(),
                ("Ping".into(), pal().muted),
                ("Update every".into(), pal().muted),
                ("Last update".into(), pal().muted),
                ("Reconnects".into(), pal().muted),
            ],
            None,
        )];
        for (name, c) in [("Market data", self.m.conn[0]), ("Account", self.m.conn[1])] {
            let (tint, state) = if !c.seen {
                (pal().muted, "not connected")
            } else if c.up {
                (pal().bid, "connected")
            } else if c.reconnects > 0 {
                (pal().warn, "reconnecting")
            } else {
                (pal().ask, "disconnected")
            };
            let ping = if c.up && c.rtt_us != 0 { (millis(((c.rtt_us + 500) / 1000) as u64), if c.rtt_us > 250_000 { pal().warn } else { pal().text }) } else { none() };
            rows.push(line([(name.into(), pal().text), (state.into(), tint), ping, none(), none(), if c.seen { (c.reconnects.to_string(), pal().muted) } else { none() }], Some(tint)));
        }
        if let Some(market) = self.m.market() {
            for (name, clock) in [("Order book", market.book_clock), ("Best bid and offer", market.bbo_clock), ("Mark price", market.ctx_clock)] {
                let quiet = clock.quiet();
                let state = match clock.age_ms() {
                    None => "waiting",
                    Some(_) if quiet => "quiet",
                    _ => "live",
                };
                rows.push(line(
                    [
                        (name.into(), pal().text),
                        (state.into(), if quiet { pal().warn } else { pal().muted }),
                        none(),
                        if clock.cadence_ms != 0 { (millis(clock.cadence_ms), pal().muted) } else { none() },
                        clock.age_ms().map_or_else(none, |age| (millis(age), if quiet { pal().warn } else { pal().muted })),
                        none(),
                    ],
                    None,
                ));
            }
        }
        let budget = self.m.rate_budget.map(|left| {
            div().flex().gap(px(16.)).mt_2().child("Action budget").child(txt(
                format!("{} left at the venue", num::count(left)),
                if left < 100 { pal().ask } else if left < 1_000 { pal().warn } else { pal().muted },
            ))
        });
        let notices: Vec<_> = self
            .m
            .notices
            .iter()
            .rev()
            .map(|n| div().text_color(match n.level { 2.. => pal().ask, 1 => pal().warn, _ => pal().muted }).child(n.text.clone()))
            .collect();
        div()
            .size_full()
            .flex()
            .gap(px(32.))
            .child(div().flex_none().w(px(widths.iter().sum::<f32>() + 8.)).h_full().child(scroll_y("status", &self.panels.panel_y, div().flex().flex_col().children(rows).children(budget))))
            .child(
                div()
                    .id("notices")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(txt(if notices.is_empty() { "No notices yet." } else { "Notices, newest first" }, pal().muted))
                    .children(notices),
            )
            .into_any_element()
    }
}

pub struct PositionLeg {
    pub present: bool,
    pub valid: bool,
    pub trigger: i64,
    pub sz: i64,
    pub full: bool,
    pub pnl: i64,
    pub roe: i64,
    pub error: &'static str,
}

fn leg_size(text: &str, sz_coin: bool, abs_size: i64, szd: u8) -> Result<i64, &'static str> {
    if text.is_empty() {
        return Ok(abs_size);
    }
    let pct = !sz_coin;
    let value = num::input(text).filter(|v| *v > 0).ok_or(if pct { "size percent must be positive" } else { "size must be positive" })?;
    if if pct { value > 100 * SCALE } else { value > abs_size } {
        return Err(if pct { "size cannot exceed 100% of the position" } else { "size is larger than the position" });
    }
    let value = if pct { num::mul_div(abs_size, value, 100 * SCALE) } else { value };
    let sz = num::round_sz(value, szd);
    if sz <= 0 { Err("size rounds to zero at this coin's precision") } else { Ok(sz) }
}

pub fn resolve_leg(px_text: &str, pct: bool, sz_text: &str, sz_coin: bool, is_tp: bool, p: &Position, mark: i64, szd: u8) -> PositionLeg {
    let mut leg = PositionLeg { present: !px_text.is_empty(), valid: false, trigger: 0, sz: 0, full: false, pnl: 0, roe: 0, error: "" };
    if !leg.present {
        return leg;
    }
    let fail = |mut leg: PositionLeg, error| {
        leg.error = error;
        leg
    };
    if p.entry_px <= 0 {
        return fail(leg, "no entry price on this position yet");
    }
    let is_long = p.szi > 0;
    let above = is_long == is_tp;
    let leverage = p.leverage.value.max(1);
    let raw = if pct {
        let Some(pct) = num::input(px_text).filter(|v| *v > 0) else { return fail(leg, "percent must be a positive number") };
        let delta = (p.entry_px as i128 * pct as i128 / (100 * SCALE as i128 * leverage as i128)) as i64;
        let raw = if above { p.entry_px + delta } else { p.entry_px - delta };
        if raw <= 0 {
            return fail(leg, "percent is larger than the whole position");
        }
        raw
    } else {
        match num::input(px_text).filter(|v| *v > 0) {
            Some(v) => v,
            None => return fail(leg, "trigger must be a positive price"),
        }
    };
    leg.trigger = num::passive_px(raw, !is_long, szd);
    if leg.trigger <= 0 {
        return fail(leg, "trigger rounds to zero at this tick size");
    }
    let current = if mark > 0 { mark } else { p.entry_px };
    if if above { leg.trigger <= current } else { leg.trigger >= current } {
        let error = match (mark > 0, above, is_tp) {
            (false, ..) => "no mark price for this coin yet",
            (true, true, true) => "take profit must be above the mark price",
            (true, true, false) => "stop loss must be above the mark price",
            (true, false, true) => "take profit must be below the mark price",
            (true, false, false) => "stop loss must be below the mark price",
        };
        return fail(leg, error);
    }
    let abs_size = p.szi.abs();
    leg.sz = match leg_size(sz_text, sz_coin, abs_size, szd) {
        Ok(sz) => sz,
        Err(error) => return fail(leg, error),
    };
    leg.full = leg.sz >= abs_size;
    leg.pnl = notional(if is_long { leg.trigger - p.entry_px } else { p.entry_px - leg.trigger }, leg.sz);
    let movement = num::change(p.entry_px, leg.trigger);
    leg.roe = model::roe_from_price_move(if is_long { movement } else { -movement }, leverage);
    leg.valid = true;
    leg
}

impl Parsec {
    pub fn tpsl_leg(&self, is_tp: bool, p: &Position, cx: &App) -> PositionLeg {
        let leg = if is_tp { &self.panels.tp } else { &self.panels.sl };
        let (mark, _) = self.row_mark(p);
        resolve_leg(leg.px.read(cx).text(), leg.pct, leg.sz.read(cx).text(), leg.sz_coin, is_tp, p, mark, self.m.sz_decimals(&p.coin))
    }

    pub fn switch_leg_unit(&mut self, is_tp: bool, pct: bool, cx: &mut Context<Self>) {
        let Some(p) = self.panels.tpsl.as_deref().and_then(|c| self.m.position(c)).cloned() else { return };
        let typed = self.tpsl_leg(is_tp, &p, cx);
        let szd = self.m.sz_decimals(&p.coin);
        let leg = if is_tp { &mut self.panels.tp } else { &mut self.panels.sl };
        if leg.pct == pct || (pct && typed.valid && if is_tp { typed.roe <= 0 } else { typed.roe >= 0 }) {
            return;
        }
        leg.pct = pct;
        if typed.valid {
            let text = if pct {
                let pct_1e2 = typed.roe.abs() / (SCALE / 10_000);
                format!("{}.{:02}", pct_1e2 / 100, pct_1e2 % 100)
            } else {
                num::px(typed.trigger, szd)
            };
            leg.px.update(cx, |i, cx| i.set(&text, cx));
        }
    }

    pub fn switch_leg_size_unit(&mut self, is_tp: bool, coin_unit: bool, cx: &mut Context<Self>) {
        let Some(p) = self.panels.tpsl.as_deref().and_then(|c| self.m.position(c)).cloned() else { return };
        let szd = self.m.sz_decimals(&p.coin);
        let leg = if is_tp { &mut self.panels.tp } else { &mut self.panels.sl };
        if leg.sz_coin == coin_unit {
            return;
        }
        let text = leg.sz.read(cx).text().to_string();
        let sz = leg_size(&text, leg.sz_coin, p.szi.abs(), szd).unwrap_or(0);
        leg.sz_coin = coin_unit;
        if text.is_empty() || sz <= 0 {
            return;
        }
        let shown = if coin_unit { num::qty(sz, szd) } else { (sz as i128 * 100 / p.szi.abs() as i128).to_string() };
        leg.sz.update(cx, |i, cx| i.set(&shown, cx));
    }

    pub fn submit_tpsl(&mut self, p: &Position, tp: &PositionLeg, sl: &PositionLeg) {
        let szd = self.m.sz_decimals(&p.coin);
        let Some((asset, _)) = self.m.asset(&p.coin) else { return };
        let is_buy = p.szi < 0;
        let grouping = if (!tp.valid || tp.full) && (!sl.valid || sl.full) { "positionTpsl" } else { "na" };
        let mut orders = Vec::new();
        let mut what = Vec::new();
        for (leg, is_tp) in [(tp, true), (sl, false)] {
            if !leg.valid || leg.sz <= 0 {
                continue;
            }
            let limit_px = if self.panels.limit { leg.trigger } else { num::marketable_px(leg.trigger, is_buy, szd) };
            orders.push(OrderWire::trigger(asset, is_buy, limit_px, leg.trigger, leg.sz, !self.panels.limit, is_tp));
            what.push(format!("{} {}", if is_tp { "take profit" } else { "stop loss" }, num::qty(leg.sz, szd)));
        }
        if orders.is_empty() {
            return self.note("TP/SL not sent: nothing to place".into(), true);
        }
        let sent = self.m.place(&p.coin, orders, grouping);
        self.note(format!("{}{} on {}", if sent { "Sent: " } else { "Not sent: " }, what.join(" + "), p.coin), !sent);
    }
}

fn para(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().text_color(color).whitespace_normal().child(text.into())
}

fn rule() -> AnyElement {
    div().h(px(1.)).bg(pal().border).my_1().into_any_element()
}

impl Parsec {
    pub fn position_modal(&mut self, cx: &mut Context<Self>) -> Option<(&'static str, f32, Vec<AnyElement>)> {
        let slippage = format!("{:.1}%", num::SLIPPAGE_BPS as f64 / 100.);
        if self.panels.confirm_all {
            let n = self.m.positions().count();
            if n == 0 {
                self.panels.confirm_all = false;
                return None;
            }
            let body = vec![
                txt(format!("Close all {n} positions at market?"), pal().text).into_any_element(),
                txt(format!("Each is sent as a reduce-only IOC at up to {slippage} slippage."), pal().muted).into_any_element(),
                rule(),
                div()
                    .flex()
                    .gap_2()
                    .child(button("close-all-yes", "Close all", true).on_click(cx.listener(|this, _, _, cx| {
                        let coins: Vec<String> = this.m.positions().map(|p| p.coin.clone()).collect();
                        for coin in coins {
                            this.close_position(&coin);
                        }
                        this.panels.confirm_all = false;
                        cx.notify();
                    })))
                    .child(button("close-all-no", "Cancel", true).on_click(cx.listener(|this, _, _, cx| {
                        this.panels.confirm_all = false;
                        cx.notify();
                    })))
                    .into_any_element(),
            ];
            return Some(("Close All Positions", 460., body));
        }
        if let Some(coin) = self.panels.confirm_close.clone() {
            let Some(p) = self.m.position(&coin).cloned() else {
                self.panels.confirm_close = None;
                return None;
            };
            let szd = self.m.sz_decimals(&coin);
            let (mark, _) = self.row_mark(&p);
            let (pnl, _) = self.row_pnl(&p);
            let body = vec![
                txt(format!("Close {} {coin} ({}) at market?", num::qty(p.szi.abs(), szd), if p.szi > 0 { "long" } else { "short" }), pal().text).into_any_element(),
                txt(format!("Mark {} -- reduce-only IOC at up to {slippage} slippage.", num::px(mark, szd)), pal().muted).into_any_element(),
                txt(format!("Realizes {} before fees", num::usd(pnl)), signed(pnl)).into_any_element(),
                rule(),
                div()
                    .flex()
                    .gap_2()
                    .child(button("close-yes", "Close position", true).on_click(cx.listener(move |this, _, _, cx| {
                        this.close_position(&coin);
                        this.panels.confirm_close = None;
                        cx.notify();
                    })))
                    .child(button("close-no", "Cancel", true).on_click(cx.listener(|this, _, _, cx| {
                        this.panels.confirm_close = None;
                        cx.notify();
                    })))
                    .into_any_element(),
            ];
            return Some(("Close Position", 460., body));
        }
        let coin = self.panels.tpsl.clone()?;
        let Some(p) = self.m.position(&coin).cloned() else {
            self.panels.tpsl = None;
            return None;
        };
        Some(("Take Profit / Stop Loss", 640., self.tpsl_body(&p, cx)))
    }

    fn tpsl_body(&mut self, p: &Position, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let coin = p.coin.clone();
        let szd = self.m.sz_decimals(&coin);
        let abs_size = p.szi.abs();
        let mut body = vec![
            txt(format!("{coin} {} -- {} {coin}, entry {}", if p.szi > 0 { "long" } else { "short" }, num::qty(abs_size, szd), num::px(p.entry_px, szd)), pal().text).into_any_element(),
            para("Reduce-only triggers. Leave a price blank to skip that leg, a size blank to use the whole position. The dialog stays open, so a scaled exit can be built one tranche at a time. A trigger in % is a move of the position (leverage included); a size in % is a share of the position.", pal().muted).into_any_element(),
            div()
                .child(
                    checkbox("tpsl-dialog-limit", "Limit TP/SL", self.panels.limit)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.panels.limit = !this.panels.limit;
                            cx.notify();
                        }))
                        .tooltip(tip("Checked: a triggered leg rests a limit order at its trigger price\n(no slippage, but it may not fill on a gap).\nUnchecked: a triggered leg fires a market order.")),
                )
                .into_any_element(),
            rule(),
            txt("Resting triggers", pal().muted).into_any_element(),
        ];
        let (mut covered_tp, mut covered_sl) = (0, 0);
        let resting: Vec<Order> = self.m.open_orders.iter().filter(|o| o.coin == coin && o.is_trigger && o.trigger_px > 0).cloned().collect();
        for o in &resting {
            let covers = if o.sz > 0 { o.sz } else { abs_size };
            if o.is_tp() { covered_tp += covers } else { covered_sl += covers }
            let target = o.clone();
            body.push(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(txt(if o.is_tp() { "TP" } else { "SL" }, if o.is_tp() { pal().bid } else { pal().warn }).w(px(24.)))
                    .child(txt(format!("{}   {} {}", num::px(o.trigger_px, szd), order_size(o, szd), if o.sz > 0 { coin.as_str() } else { "" }), pal().text))
                    .child(small_button(SharedString::from(format!("tpsl-cancel-{}", o.oid)), "Cancel").on_click(cx.listener(move |this, _, _, cx| {
                        this.m.cancel(&target);
                        this.note("Sent: cancel trigger".into(), false);
                        cx.notify();
                    })))
                    .into_any_element(),
            );
        }
        if resting.is_empty() {
            body.push(txt("  none -- this position is unprotected", pal().muted).into_any_element());
        } else {
            body.push(
                txt(
                    format!(
                        "Uncovered: {} {coin} by take profit, {} {coin} by stop loss",
                        num::qty(abs_size - covered_tp.min(abs_size), szd),
                        num::qty(abs_size - covered_sl.min(abs_size), szd)
                    ),
                    pal().muted,
                )
                .into_any_element(),
            );
        }
        body.push(rule());
        let tp = self.tpsl_leg(true, p, cx);
        let sl = self.tpsl_leg(false, p, cx);
        for (is_tp, leg) in [(true, &tp), (false, &sl)] {
            body.push(self.leg_row(is_tp, &coin, cx).into_any_element());
            if leg.present && !leg.valid {
                body.push(txt(format!("  {}", if leg.error.is_empty() { "invalid" } else { leg.error }), pal().ask).into_any_element());
            } else if leg.valid {
                body.push(
                    txt(
                        format!(
                            "  closes {} {coin} at {} -- {} ({} on margin)",
                            num::qty(leg.sz, szd),
                            num::px(leg.trigger, szd),
                            num::usd_fine(leg.pnl),
                            num::pct(leg.roe, 2)
                        ),
                        signed(leg.pnl),
                    )
                    .into_any_element(),
                );
            }
        }
        let (liq, estimate) = self.m.liquidation(p);
        if sl.valid && model::stop_beyond_liquidation(sl.trigger, liq, p.szi) {
            body.push(
                para(format!("Stop is past the {}liquidation price {} -- you are liquidated before it can trigger", if estimate { "estimated " } else { "" }, num::px(liq, szd)), pal().warn)
                    .into_any_element(),
            );
        }
        if tp.valid && covered_tp + tp.sz > abs_size {
            body.push(txt("Take profits would total more than the position.", pal().warn).into_any_element());
        }
        if sl.valid && covered_sl + sl.sz > abs_size {
            body.push(txt("Stops would total more than the position.", pal().warn).into_any_element());
        }
        body.push(rule());
        let can_place = (tp.valid || sl.valid) && !(tp.present && !tp.valid) && !(sl.present && !sl.valid);
        let position = p.clone();
        body.push(
            div()
                .flex()
                .gap_2()
                .child(button("tpsl-place", "Place", can_place).when(can_place, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        let tp = this.tpsl_leg(true, &position, cx);
                        let sl = this.tpsl_leg(false, &position, cx);
                        this.submit_tpsl(&position, &tp, &sl);
                        this.panels.tp.px.update(cx, |i, cx| i.clear(cx));
                        this.panels.sl.px.update(cx, |i, cx| i.clear(cx));
                        cx.notify();
                    }))
                }))
                .child(button("tpsl-done", "Done", true).on_click(cx.listener(|this, _, window, cx| {
                    this.panels.tpsl = None;
                    window.focus(&this.root_focus, cx);
                    cx.notify();
                })))
                .into_any_element(),
        );
        if let Some((text, error, _)) = self.panels.note.clone().filter(|(_, _, at)| now_ms() - at <= 6_000) {
            body.push(txt(text, if error { pal().ask } else { pal().bid }).into_any_element());
        }
        body
    }

    fn leg_row(&self, is_tp: bool, coin: &str, cx: &mut Context<Self>) -> Div {
        let leg = if is_tp { &self.panels.tp } else { &self.panels.sl };
        let (unit_menu, size_menu) = (Popup::LegUnit(is_tp), Popup::LegSizeUnit(is_tp));
        let open = self.open;
        let units = [("price", false), ("%", true)].map(|(label, pct)| {
            menu_item(SharedString::from(format!("leg-unit-{is_tp}-{pct}")), label, leg.pct == pct).on_click(cx.listener(move |this, _, _, cx| {
                this.open = None;
                this.switch_leg_unit(is_tp, pct, cx);
                cx.notify();
            }))
        });
        let size_units = [("%".to_string(), false), (coin.to_string(), true)].map(|(label, coin_unit)| {
            menu_item(SharedString::from(format!("leg-size-{is_tp}-{coin_unit}")), label, leg.sz_coin == coin_unit).on_click(cx.listener(move |this, _, _, cx| {
                this.open = None;
                this.switch_leg_size_unit(is_tp, coin_unit, cx);
                cx.notify();
            }))
        });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().w(px(130.)).child(leg.px.clone()))
            .child(
                div()
                    .child(dropdown(SharedString::from(format!("leg-unit-{is_tp}")), if leg.pct { "%" } else { "price" }, 74.).on_click(cx.listener(move |this, _, w, cx| this.toggle(unit_menu, w, cx))))
                    .when(open == Some(unit_menu), |d| d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children(units)))),
            )
            .child(div().w(px(100.)).child(leg.sz.clone()))
            .child(
                div()
                    .child(dropdown(SharedString::from(format!("leg-size-{is_tp}")), if leg.sz_coin { coin.to_string() } else { "%".to_string() }, 90.).on_click(cx.listener(move |this, _, w, cx| this.toggle(size_menu, w, cx))))
                    .when(open == Some(size_menu), |d| d.child(popup(div().on_mouse_down_out(Self::dismiss(cx)).children(size_units)))),
            )
            .child(txt(if is_tp { "Take profit" } else { "Stop loss" }, pal().text))
    }
}
