use super::icons::{self, icon};
use super::ticker::Ticker;
use super::theme::*;
use super::widgets::*;
use super::transfer::whole_cents;
use super::{Parsec, Popup, STATUS, TICKER, TOP_BAR, layout};
use crate::model::Auth;
use crate::num;
use crate::venue::now_ms;
use gpui::prelude::FluentBuilder;
use gpui::*;

const STATUS_TAB: usize = 6;

/// The ticker repaints on every display frame. It sits behind the cached `Parsec` view, showing
/// through a gap there, so its frames never re-render the chart, the book or the tables.
pub struct Root {
    pub parsec: Entity<Parsec>,
    pub ticker: Entity<Ticker>,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .bg(pal().canvas)
            .text_color(pal().text)
            .font_family(ui_font().family)
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(TEXT))
            .line_height(px(LINE))
            .child(div().absolute().top(px(TOP_BAR)).left_0().right_0().h(px(TICKER)).child(self.ticker.clone()))
            .child(AnyView::from(self.parsec.clone()).cached(StyleRefinement::default().absolute().top_0().left_0().size_full()))
    }
}

pub fn short(address: &str) -> String {
    format!("{}…{}", &address[..6], &address[address.len() - 4..])
}

impl Parsec {
    pub fn top_bar(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dark = self.appearance == Appearance::Dark;
        let connect = match self.m.auth() {
            Auth::NoKeystore => Some("Connect account"),
            Auth::Locked | Auth::Failed(_) => Some("Unlock account"),
            Auth::Unlocking => Some("Unlocking..."),
            Auth::Expired => Some("Agent expired"),
            Auth::Unlocked => None,
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(connect.map(|label| {
                button("connect-account", label, true).tone(Tone::Primary).lead(icons::WALLET).on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx)))
            }))
            .when(self.m.session.is_some(), |d| {
                d.child(button("deposit", "Deposit", true).tone(Tone::Primary).lead(icons::DEPOSIT).on_click(cx.listener(|this, _, window, cx| this.open_transfer(false, window, cx))))
                    .child(button("withdraw", "Withdraw", true).lead(icons::WITHDRAW).on_click(cx.listener(|this, _, window, cx| this.open_transfer(true, window, cx))))
                    .children(self.wallet_menu(cx))
            })
            .child(
                icon_button("appearance", if dark { icons::SUN } else { icons::MOON })
                    .tooltip(if dark { "Switch to light mode" } else { "Switch to dark mode" })
                    .on_click(cx.listener(|this, _, _, cx| this.flip_appearance(cx))),
            );
        div()
            .id("top-bar")
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP_BAR))
            .pl(px(if window.is_fullscreen() { 14. } else { 86. }))
            .pr(px(12.))
            .gap(px(8.))
            .bg(pal().bg)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, _| {
                    this.title_held = e.click_count == 1;
                    if e.click_count == 2 {
                        window.titlebar_double_click();
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.title_held = false))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, _| {
                if std::mem::take(&mut this.title_held) && e.pressed_button == Some(MouseButton::Left) {
                    window.start_window_move();
                }
            }))
            .child(img(if dark { icons::MARK } else { icons::MARK_LIGHT }).w(px(24.)).h(px(18.)).flex_none())
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Parsec"))
            .child(div().flex_1())
            .child(actions)
    }

    pub fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialogs.reopen();
        self.focus_dialog(window, cx);
        cx.notify();
    }

    fn wallet_menu(&self, cx: &mut Context<Self>) -> Option<Div> {
        let address = self.m.session.as_ref()?.master_address();
        let open = self.open == Some(Popup::Wallet);
        let pill = dropdown("wallet", short(&address), open).lead(icons::WALLET).on_click(cx.listener(|this, _, window, cx| this.toggle(Popup::Wallet, window, cx)));
        if !open {
            return Some(div().child(pill));
        }
        let copied = self.copied.is_some_and(|at| now_ms().saturating_sub(at) < 1_500);
        let usd = |value: Option<i64>| value.map_or("--".to_string(), |v| format!("${}", num::fixed(v, 2, true)));
        let line = |label: &'static str, value: String| div().flex().justify_between().px(px(8.)).h(px(24.)).items_center().child(txt(label, pal().muted)).child(txt(value, pal().text));
        let transferring = self.m.transferring();
        let menu = div()
            .w(px(272.))
            .on_mouse_down_out(Self::dismiss(cx))
            .child(
                menu_row("copy-address")
                    .justify_between()
                    .child(short(&address))
                    .child(div().flex().items_center().gap_1p5().text_color(if copied { pal().bid } else { pal().muted }).child(if copied { "Copied" } else { "Copy" }).child(icon(if copied { icons::CHECK } else { icons::COPY }, 13., if copied { pal().bid } else { pal().muted })))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                        this.copied = Some(now_ms());
                        cx.notify();
                    })),
            )
            .child(separator())
            .child(match self.m.spot.filter(|_| self.m.pooled == Some(true)) {
                Some((total, _)) => line("USDC balance", usd(Some(total))),
                None => line("Account value", usd(self.m.marks().map(|m| m.account_value))),
            })
            .child(line("Withdrawable", usd(self.m.withdrawable().map(whole_cents))))
            .child(separator())
            .child(
                menu_row("disconnect")
                    .text_color(pal().ask)
                    .child(icon(icons::POWER, 14., pal().ask))
                    .child("Disconnect")
                    .when(transferring, |d| d.opacity(0.45).cursor_default())
                    .when(!transferring, |d| d.on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx)))),
            )
            .child(
                div()
                    .px(px(8.))
                    .pb(px(5.))
                    .text_size(px(SMALL))
                    .text_color(pal().muted)
                    .child(if transferring { "Wait for the transfer to finish first." } else { "Locks trading here. Orders and positions stay on Hyperliquid." }),
            );
        Some(div().child(pill).child(popup(menu)))
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = None;
        self.m.disconnect();
        self.dialogs.lock();
        self.panels.forget();
        self.ticket.forget();
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    pub fn status_bar(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nudge = text_nudge(window, SMALL);
        let quotes = self.m.market().is_some_and(|m| m.bid.is_some() || m.ask.is_some());
        let account = self.m.account.is_some();
        let widest = text_width(window, "0000 ms", SMALL).ceil();
        let conn = |id: &'static str, i: usize, healthy: bool, help: &'static str, cx: &mut Context<Self>| {
            let c = self.m.conn[i];
            let (color, text) = if !c.seen {
                (pal().faint, "--".to_string())
            } else if !c.up {
                if c.reconnects > 0 { (pal().warn, "retrying".into()) } else { (pal().ask, "down".into()) }
            } else {
                (if healthy { pal().bid } else { pal().warn }, if c.rtt_us == 0 { "--".into() } else { format!("{} ms", (c.rtt_us + 500) / 1000) })
            };
            let slow = !c.up && c.seen || c.rtt_us > 250_000;
            div()
                .id(id)
                .h_full()
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(pal().hover))
                .child(status_dot(color, c.up))
                .child(txt(id, pal().muted).relative().top(px(nudge)))
                .child(slot(text, if slow { pal().warn } else { pal().text }, widest, false).relative().top(px(nudge)))
                .tooltip(tip(help))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bottom_tab = STATUS_TAB;
                    cx.notify();
                }))
        };
        let market = conn("Market", 0, quotes, "The market data connection and its ping round trip. A quote is about half\nthat old when it arrives. Amber: connected, but no quotes yet.", cx);
        let account = conn("Account", 1, account, "The account connection and its ping round trip. An order costs the whole\nround trip before its acknowledgement is back. Amber: connected, but the\naccount has not loaded yet.", cx);
        let (network, tint) = if self.m.mainnet { ("Mainnet", pal().text) } else { ("Testnet", pal().warn) };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(STATUS))
            .px(px(8.))
            .gap(px(6.))
            .bg(pal().sunken)
            .border_t_1()
            .border_color(pal().canvas)
            .text_size(px(SMALL))
            .child(market)
            .child(account)
            .child(div().flex_1())
            .when(self.sizes != layout::Sizes::default(), |d| {
                d.child(small_button("reset-layout", "Reset layout").height(18.).tone(Tone::Ghost).tooltip("Put every panel and chart split back to its default size.").on_click(cx.listener(|this, _, _, cx| {
                    this.sizes = layout::Sizes::default();
                    cx.notify();
                })))
            })
            .child(div().flex().gap(px(5.)).px(px(6.)).relative().top(px(nudge)).child(txt("Hyperliquid", pal().muted)).child(txt(network, tint)))
    }
}
