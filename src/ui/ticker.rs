use super::icons;
use super::theme::*;
use super::widgets::*;
use super::{Parsec, TICKER};
use crate::num;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::time::Instant;

const SPEED: f32 = 30.;
const PAD: f32 = 14.;
const GAP: f32 = 7.;
const LEAD: f32 = 40.;

#[derive(Clone, PartialEq)]
pub struct Item {
    pub coin: SharedString,
    pub price: String,
    pub change: i64,
}

pub struct Ticker {
    parsec: WeakEntity<Parsec>,
    items: Vec<Item>,
    widths: Option<Vec<[f32; 3]>>,
    favorites: bool,
    can_switch: bool,
    offset: f32,
    last_frame: Option<Instant>,
    hovered: bool,
}

impl Ticker {
    pub fn new(parsec: WeakEntity<Parsec>) -> Self {
        Self { parsec, items: Vec::new(), widths: None, favorites: false, can_switch: false, offset: 0., last_frame: None, hovered: false }
    }

    pub fn set(&mut self, items: Vec<Item>, favorites: bool, can_switch: bool, cx: &mut Context<Self>) {
        if self.items != items || self.favorites != favorites || self.can_switch != can_switch {
            (self.items, self.favorites, self.can_switch) = (items, favorites, can_switch);
            self.widths = None;
            cx.notify();
        }
    }

    fn advance(&mut self, total: f32, moving: bool) {
        let now = Instant::now();
        let elapsed = self.last_frame.replace(now).map_or(0., |last| now.duration_since(last).as_secs_f32().min(0.1));
        if moving {
            self.offset += elapsed * SPEED;
        }
        self.offset = if total > 0. { self.offset.rem_euclid(total) } else { 0. };
    }
}

impl Render for Ticker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let widths = self.widths.take().unwrap_or_else(|| {
            let measure = |item: &Item| {
                let digits: String = item.price.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
                let change = text_width(window, "+00.00%", SMALL).max(text_width(window, &percent(item.change), SMALL));
                [text_width(window, &item.coin, SMALL).ceil() + 1., text_width(window, &digits, SMALL).ceil() + 1., change.ceil() + 1.]
            };
            self.items.iter().map(measure).collect()
        });
        let total: f32 = widths.iter().map(|w| w.iter().sum::<f32>() + 2. * GAP + 2. * PAD).sum();
        let room = f32::from(window.viewport_size().width) - LEAD;
        let overflowing = total > room;
        let moving = overflowing && !self.hovered && !cx.reduce_motion();
        self.advance(if overflowing { total } else { 0. }, moving);
        if moving {
            window.request_animation_frame();
        }
        let copies = if overflowing { 2 } else { 1 };
        let (parsec, switch) = (&self.parsec, self.parsec.clone());
        let row = div().absolute().top_0().bottom_0().left(px(-self.offset)).flex().children((0..copies).flat_map(|copy| self.items.iter().zip(&widths).enumerate().map(move |(i, pair)| (copy * 1000 + i, pair))).map(|(id, (item, w))| {
            let (coin, parsec) = (item.coin.clone(), parsec.clone());
            div()
                .id(("tick", id))
                .h_full()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(GAP))
                .px(px(PAD))
                .cursor_pointer()
                .hover(|s| s.bg(pal().hover))
                .child(slot(item.coin.clone(), pal().text, w[0], false).font_weight(FontWeight::SEMIBOLD))
                .child(slot(item.price.clone(), pal().muted, w[1], false))
                .child(slot(percent(item.change), signed(item.change), w[2], false))
                .on_click(move |_, _, cx| {
                    let _ = parsec.update(cx, |parsec, cx| parsec.pick_coin(&coin, cx));
                })
        }));
        let fade = |left: bool| {
            let (from, to) = if left { (1., 0.) } else { (0., 1.) };
            let edge = div().absolute().top_0().bottom_0().w(px(28.)).bg(linear_gradient(90., linear_color_stop(pal().sunken.opacity(from), 0.), linear_color_stop(pal().sunken.opacity(to), 1.)));
            if left { edge.left_0() } else { edge.right_0() }
        };
        let favorites = self.favorites;
        let view = div()
            .size_full()
            .h(px(TICKER))
            .flex()
            .items_center()
            .bg(pal().sunken)
            .border_t_1()
            .border_b_1()
            .border_color(pal().canvas)
            .text_size(px(SMALL))
            .child(
                div().w(px(LEAD)).flex_none().flex().justify_center().child(
                    icon_button("ticker-mode", if favorites { icons::STAR_FILLED } else { icons::STAR })
                        .height(20.)
                        .active(favorites)
                        .tooltip(match (favorites, self.can_switch) {
                            (true, _) => "Showing your favorites. Click for the top coins by volume.",
                            (false, true) => "Showing the top coins by volume. Click for your favorites.",
                            (false, false) => "Showing the top coins by volume. Star a coin to follow it here instead.",
                        })
                        .on_click(move |_, _, cx| {
                            let _ = switch.update(cx, |parsec, cx| parsec.switch_ticker(cx));
                        }),
                ),
            )
            .child(
                div()
                    .id("ticker-track")
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        this.hovered = *over;
                        this.last_frame = None;
                        cx.notify();
                    }))
                    .child(row)
                    .when(overflowing, |d| d.child(fade(true)).child(fade(false))),
            );
        self.widths = Some(widths);
        view
    }
}

pub fn percent(change: i64) -> String {
    format!("{}{}", if change > 0 { "+" } else { "" }, num::pct(change, 2))
}
