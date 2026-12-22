use super::icons::{self, icon};
use super::theme::*;
use super::ticker::percent;
use super::widgets::*;
use super::{Parsec, Popup};
use crate::model::seconds_to_funding;
use crate::num::{self, notional};
use crate::venue::now_ms;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::ops::Range;

const PICKER_ROW: f32 = 30.;
const PICKER_COLS: [f32; 4] = [150., 96., 80., 92.];

fn compact_usd(value: i64) -> String {
    let dollars = value as f64 / num::SCALE as f64;
    match dollars {
        d if d >= 1e9 => format!("${:.2}B", d / 1e9),
        d if d >= 1e6 => format!("${:.2}M", d / 1e6),
        d if d >= 1e3 => format!("${:.1}K", d / 1e3),
        d => format!("${d:.0}"),
    }
}

impl Parsec {
    pub fn instrument_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let gap = if f32::from(window.viewport_size().width) < 1100. { 14. } else { 26. };
        let strip = div().flex().flex_none().flex_wrap().items_center().min_h(px(54.)).py(px(7.)).px(px(8.)).gap_x(px(gap)).gap_y(px(6.)).bg(pal().bg).border_t_1().border_b_1().border_color(pal().canvas);
        if self.m.universe.is_empty() {
            return strip.child(txt("loading markets...", pal().muted).px(px(8.)));
        }
        let coin = self.m.coin.clone();
        let open = self.open == Some(Popup::Coin);
        let starred = self.favorites.contains(&coin);
        let star_coin = coin.clone();
        let picker = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                icon_button("star-coin", if starred { icons::STAR_FILLED } else { icons::STAR })
                    .active(starred)
                    .tooltip(if starred { "Remove from favorites" } else { "Add to favorites" })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_favorite(&star_coin, cx))),
            )
            .child(
                div()
                    .child(dropdown("coin", coin.clone(), open).tone(Tone::Plain).height(34.).text(18.).on_click(cx.listener(|this, _, window, cx| this.toggle(Popup::Coin, window, cx))))
                    .when(open, |d| d.child(self.coin_popup(None, cx))),
            )
            .children(self.leverage_badge(cx));
        let Some(market) = self.m.market().filter(|m| m.ctx_clock.age_ms().is_some()) else {
            return strip.child(picker).child(txt("waiting for market data...", pal().muted));
        };
        let ctx = market.ctx;
        let szd = self.m.sz_decimals(&coin);
        let mark = num::px(ctx.mark_px, szd);
        if self.panels.price.0 != coin || mark.len() > self.panels.price.1 {
            self.panels.price = (coin.clone(), mark.len());
        }
        let price: String = "0".repeat(self.panels.price.1.max(1));
        let metric = |label: &'static str, widest: &str, value: String, color: Rgba| {
            let width = text_width(window, label, SMALL).max(text_width(window, widest, TEXT)).ceil() + 1.;
            div().id(label).flex().flex_col().gap(px(2.)).child(txt(label, pal().muted).text_size(px(SMALL))).child(slot(value, color, width, false))
        };
        let (change, moved) = if ctx.prev_day_px > 0 { (num::change(ctx.prev_day_px, ctx.mark_px), ctx.mark_px - ctx.prev_day_px) } else { (0, 0) };
        let sign = if moved > 0 { "+" } else { "" };
        let funding_s = seconds_to_funding(now_ms());
        let funding_w = text_width(window, "-0.0000%", TEXT).ceil() + 1.;
        strip
            .child(picker)
            .child(metric("Mark", &price, mark, pal().text).tooltip(tip("Mark price: what margin, P&L and liquidations are measured against.")))
            .child(metric("Oracle", &price, num::px(ctx.oracle_px, szd), pal().text))
            .child(metric("24h Change", &format!("-{price} / -000.00%"), format!("{sign}{} / {}", num::px(moved, szd), percent(change)), signed(change)))
            .child(metric("24h Volume", "$00,000,000,000", num::usd(ctx.day_ntl_vlm).split('.').next().unwrap_or_default().to_string(), pal().text))
            .child(metric("Open Interest", "$00,000,000,000", num::usd(notional(ctx.mark_px, ctx.open_interest)).split('.').next().unwrap_or_default().to_string(), pal().text))
            .child(
                div().flex().flex_col().gap(px(2.)).child(txt("Funding / Countdown", pal().muted).text_size(px(SMALL))).child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(slot(num::pct(ctx.funding, 4), signed(ctx.funding), funding_w, false))
                        .child(slot(num::clock(funding_s), if funding_s <= 60 { pal().warn } else { pal().text }, text_width(window, "00:00:00", TEXT).ceil() + 1., false)),
                ),
            )
    }

    fn leverage_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let coin = &self.m.coin;
        let max = self.m.asset(coin).map(|(_, a)| a.max_leverage).filter(|l| *l > 0)?;
        Some(match self.m.leverage(coin).map(|(leverage, cross)| (leverage.min(max), cross)) {
            Some((leverage, cross)) => small_button("leverage-badge", format!("{leverage}x"))
                .active(true)
                .tooltip(format!("Your {coin} leverage: {leverage}x {}. The most this market allows is {max}x.\nClick to change it.", if cross { "cross" } else { "isolated" }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ticket.edit_leverage(&this.m);
                    cx.notify();
                }))
                .into_any_element(),
            None => div()
                .id("leverage-max")
                .h(px(20.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .bg(wash(0.05))
                .text_size(px(SMALL))
                .text_color(pal().muted)
                .tooltip(tip("The most leverage this market allows. Yours shows here once an account is connected."))
                .child(format!("max {max}x"))
                .into_any_element(),
        })
    }

    pub fn toggle_favorite(&mut self, coin: &str, cx: &mut Context<Self>) {
        match self.favorites.iter().position(|c| c == coin) {
            Some(at) => drop(self.favorites.remove(at)),
            None => self.favorites.push(coin.to_string()),
        }
        self.sync_ticker(cx);
        cx.notify();
    }

    pub fn order_coins(&mut self) {
        let ranked = self.m.by_volume();
        let (mut first, rest): (Vec<String>, Vec<String>) = ranked.into_iter().partition(|c| self.favorites.contains(c));
        first.extend(rest);
        self.coin_order = first;
    }

    pub fn coin_popup(&mut self, pane: Option<usize>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = self.coin_search.read(cx).text().to_lowercase();
        let items: Vec<String> = self.coin_order.iter().filter(|name| name.to_lowercase().contains(&filter)).cloned().collect();
        let selected = pane.map_or_else(|| self.m.coin.clone(), |k| self.pane_coin(k));
        let n = items.len();
        let head = |label: &'static str, i: usize| slot(label, pal().muted, PICKER_COLS[i], i > 0);
        let list = uniform_list(
            "coin-list",
            n,
            cx.processor(move |this, range: Range<usize>, _, cx| range.filter_map(|i| items.get(i)).map(|name| this.coin_row(name, *name == selected, pane, cx)).collect::<Vec<_>>()),
        );
        popup(
            div()
                .w(px(PICKER_COLS.iter().sum::<f32>() + 66.))
                .flex()
                .flex_col()
                .on_mouse_down_out(Self::dismiss(cx))
                .child(div().h(px(FIELD)).flex_none().px(px(10.)).child(self.coin_search.clone()))
                .child(separator().my_0())
                .child(div().flex().items_center().h(px(28.)).pl(px(38.)).pr(px(12.)).text_size(px(SMALL)).child(head("Market", 0)).child(head("Price", 1)).child(head("24h", 2)).child(head("Volume", 3)))
                .child(if n == 0 { txt("No matching markets", pal().muted).px(px(12.)).pb(px(10.)).into_any_element() } else { list.h(px(PICKER_ROW * n.min(13) as f32)).into_any_element() }),
        )
    }

    fn coin_row(&self, name: &str, selected: bool, pane: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let starred = self.favorites.iter().any(|c| c == name);
        let max = self.m.asset(name).map_or(0, |(_, a)| a.max_leverage);
        let ctx = self.m.context(name);
        let price = ctx.map_or("--".to_string(), |c| num::px(c.mark_px, self.m.sz_decimals(name)));
        let change = ctx.filter(|c| c.prev_day_px > 0).map(|c| num::change(c.prev_day_px, c.mark_px));
        let (star, pick) = (name.to_string(), name.to_string());
        div()
            .id(SharedString::from(format!("coin-{name}")))
            .h(px(PICKER_ROW))
            .w_full()
            .flex()
            .items_center()
            .pl(px(6.))
            .pr(px(12.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(selected, |d| d.bg(pal().accent.opacity(0.12)))
            .hover(|s| s.bg(pal().selected))
            .child(
                div()
                    .id(SharedString::from(format!("star-{name}")))
                    .size(px(26.))
                    .mr(px(6.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(|s| s.bg(pal().raised))
                    .child(icon(if starred { icons::STAR_FILLED } else { icons::STAR }, 13., if starred { pal().accent } else { pal().faint }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_favorite(&star, cx);
                    })),
            )
            .child(
                div()
                    .w(px(PICKER_COLS[0]))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(txt(name.to_string(), pal().text).font_weight(FontWeight::SEMIBOLD))
                    .child(txt(format!("{max}x"), pal().muted).text_size(px(SMALL))),
            )
            .child(slot(price, pal().text, PICKER_COLS[1], true))
            .child(slot(change.map_or("--".into(), percent), change.map_or(pal().muted, signed), PICKER_COLS[2], true))
            .child(slot(ctx.map_or("--".into(), |c| compact_usd(c.day_ntl_vlm)), pal().muted, PICKER_COLS[3], true))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open = None;
                match pane {
                    Some(k) => this.pick_pane_coin(k, &pick),
                    None => this.pick_coin(&pick, cx),
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub fn pick_coin(&mut self, coin: &str, cx: &mut Context<Self>) {
        self.m.select(coin);
        self.sync_charts();
        cx.notify();
    }
}
