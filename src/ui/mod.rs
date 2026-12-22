//! UI threading model: everything here runs on GPUI's main thread. Venue events arrive on a
//! channel drained by a foreground task into `Model`, and every view reads `Model` directly.
mod chart;
mod dialogs;
mod input;
mod layout;
mod panels;
mod theme;
mod ticket;
mod transfer;

use crate::model::{INTERVALS, Model, ONE_MINUTE};
use crate::venue::{Event, Venue};
use gpui::prelude::FluentBuilder;
use gpui::*;
use input::TextInput;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use theme::*;
use tokio::sync::mpsc::UnboundedReceiver;

actions!(parsec, [Quit, Escape, UseSystemAppearance, UseLightAppearance, UseDarkAppearance]);

const TICKET_MIN: f32 = 300.;
const TICKET_MAX: f32 = 640.;
const BOOK_MIN: f32 = 260.;
const BOOK_MAX: f32 = 640.;
const CHART_MIN: f32 = 320.;
const BOTTOM_MIN: f32 = 120.;
const MAIN_MIN: f32 = 420.;
const WINDOW_MIN: (f32, f32) = (900., 560.);
const PANEL_INSET: f32 = 18.;

#[derive(Clone, Copy, PartialEq)]
pub enum Popup {
    Coin,
    Step,
    BookUnit,
    PaneCoin(usize),
    SizeUnit,
    TpUnit,
    SlUnit,
    LegUnit(bool),
    LegSizeUnit(bool),
    Appearance,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Drag {
    Pct,
    Leverage,
    Book,
    Ticket,
    Bottom,
    PaneCols,
    PaneRows,
}

pub struct Parsec {
    pub m: Model,
    side_tab: usize,
    bottom_tab: usize,
    pub open: Option<Popup>,
    coin_search: Entity<TextInput>,
    book_usd: bool,
    pub panes: Vec<chart::Pane>,
    pub active_pane: usize,
    pub ticket: ticket::Ticket,
    pub panels: panels::PanelUi,
    pub dialogs: dialogs::Dialogs,
    pub transfer: transfer::TransferUi,
    pub drag: Option<Drag>,
    pub sizes: layout::Sizes,
    pub grid_bounds: Rc<Cell<Bounds<Pixels>>>,
    layout_path: PathBuf,
    saved_layout: Option<layout::Saved>,
    pct_bounds: Rc<Cell<Bounds<Pixels>>>,
    leverage_bounds: Rc<Cell<Bounds<Pixels>>>,
    root_focus: FocusHandle,
    just_closed: Option<(Popup, Instant)>,
    appearance: Appearance,
    prefs_path: PathBuf,
}

pub fn run(mainnet: bool, keystore: PathBuf) {
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind_keys(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None), KeyBinding::new("escape", Escape, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let prefs_path = layout::prefs_path();
        let appearance = layout::load_prefs(&prefs_path).appearance;
        apply_appearance(appearance, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        set_dock_icon();
        let (venue, events) = Venue::start(mainnet);
        let bounds = cx.primary_display().map(|d| d.visible_bounds()).unwrap_or_else(|| Bounds::centered(None, size(px(1440.), px(900.)), cx));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(WINDOW_MIN.0), px(WINDOW_MIN.1))),
            titlebar: Some(TitlebarOptions { title: Some("Parsec".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| cx.new(|cx| Parsec::new(venue, events, keystore, (appearance, prefs_path), window, cx))).detach_and_log_err(cx);
        cx.activate(true);
    });
}

impl Parsec {
    fn new(venue: Venue, mut events: UnboundedReceiver<Event>, keystore: PathBuf, prefs: (Appearance, PathBuf), window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(first) = events.recv().await {
                let mut batch = vec![first];
                while let Ok(event) = events.try_recv() {
                    batch.push(event);
                }
                let applied = this.update(cx, |this, cx| {
                    for event in batch {
                        this.apply(event, cx);
                    }
                    this.sync_charts();
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if this.update(cx, |this, cx| {
                    this.m.tick();
                    if this.drag.is_none() {
                        this.save_layout();
                    }
                    cx.notify();
                })
                .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.observe_window_appearance(window, |this, window, cx| {
            if set_dark(this.appearance.is_dark(window.appearance())) {
                cx.refresh_windows();
            }
        })
        .detach();
        let coin_search = cx.new(|cx| TextInput::new(cx, "Search...", false));
        cx.subscribe(&coin_search, |_, _, _: &input::InputEvent, cx| cx.notify()).detach();
        cx.on_app_quit(|this, _| {
            this.save_layout();
            std::future::ready(())
        })
        .detach();
        let layout_path = layout::path(venue.mainnet);
        let saved_layout = layout::load(&layout_path);
        let saved = saved_layout.clone().unwrap_or_default();
        let mut m = Model::new(venue, keystore);
        let mut panes: Vec<chart::Pane> = Vec::new();
        for (k, p) in saved.panes.iter().take(chart::MAX_PANES).enumerate() {
            let interval = layout::interval_index(&p.interval).unwrap_or(ONE_MINUTE);
            let coin = if k == 0 {
                m.start_coin = Some(p.coin.clone());
                None
            } else {
                Some(p.coin.clone())
            };
            panes.push(chart::Pane::restored(coin, interval, p.log, p.volume));
        }
        if panes.is_empty() {
            panes.push(chart::Pane::new(None, ONE_MINUTE));
        }
        let mut parsec = Self {
            m,
            side_tab: 0,
            bottom_tab: 0,
            open: None,
            coin_search,
            book_usd: true,
            active_pane: saved.active.min(panes.len() - 1),
            panes,
            ticket: ticket::Ticket::new(cx),
            panels: panels::PanelUi::new(cx),
            dialogs: dialogs::Dialogs::new(cx),
            transfer: transfer::TransferUi::new(cx),
            drag: None,
            sizes: saved.sizes,
            grid_bounds: Rc::default(),
            layout_path,
            saved_layout,
            pct_bounds: Rc::default(),
            leverage_bounds: Rc::default(),
            root_focus: cx.focus_handle(),
            just_closed: None,
            appearance: prefs.0,
            prefs_path: prefs.1,
        };
        parsec.m.tick();
        parsec.focus_dialog(window, cx);
        parsec
    }

    pub fn focus_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.dialogs.first_field(&self.m, cx).unwrap_or_else(|| self.root_focus.clone());
        window.focus(&field, cx);
    }

    pub fn dismiss(cx: &mut Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(|this, _: &MouseDownEvent, _, cx| {
            if let Some(menu) = this.open.take() {
                this.just_closed = Some((menu, Instant::now()));
            }
            cx.notify();
        })
    }

    fn apply(&mut self, event: Event, cx: &mut Context<Self>) {
        let before = self.m.notices_pushed;
        self.m.apply(event);
        if self.m.notices_pushed > before {
            if let Some(notice) = self.m.notices.back().filter(|n| n.level >= 1) {
                self.ticket.note = Some((notice.text.clone(), true, crate::venue::now_ms()));
            }
        }
        self.dialogs.after_event(&self.m, cx);
    }

    pub fn toggle(&mut self, menu: Popup, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((closed, at)) = self.just_closed.take() {
            if closed == menu && at.elapsed() < Duration::from_millis(400) {
                return;
            }
        }
        self.open = if self.open == Some(menu) { None } else { Some(menu) };
        if matches!(self.open, Some(Popup::Coin | Popup::PaneCoin(_))) {
            self.coin_search.update(cx, |input, cx| input.clear(cx));
            window.focus(&self.coin_search.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn drag_to(&mut self, position: Point<Pixels>, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
        let (x, y) = (f32::from(position.x), f32::from(position.y));
        let fraction = |bounds: Bounds<Pixels>| (bounds.size.width > px(0.)).then(|| ((position.x - bounds.left()) / bounds.size.width).clamp(0., 1.));
        match drag {
            Drag::Pct => {
                if let Some(f) = fraction(self.pct_bounds.get()) {
                    self.ticket.set_pct((f * 100.).round() as i64, &self.m, cx);
                }
            }
            Drag::Leverage => {
                if let Some(f) = fraction(self.leverage_bounds.get()) {
                    self.ticket.set_leverage(f, &self.m);
                }
            }
            Drag::Ticket => self.sizes.ticket = Some((w - x).clamp(TICKET_MIN, TICKET_MAX)),
            Drag::Book => {
                let (ticket, _, _) = self.panel_sizes(w, h);
                self.sizes.book = Some((w - ticket - x).clamp(BOOK_MIN, BOOK_MAX));
            }
            Drag::Bottom => self.sizes.bottom = Some((h - y).clamp(BOTTOM_MIN, (h - MAIN_MIN).max(BOTTOM_MIN))),
            Drag::PaneCols => {
                let b = self.grid_bounds.get();
                if b.size.width > px(0.) {
                    self.sizes.cols = ((position.x - b.left()) / b.size.width).clamp(0.2, 0.8);
                }
            }
            Drag::PaneRows => {
                let b = self.grid_bounds.get();
                if b.size.height > px(0.) {
                    self.sizes.rows = ((position.y - b.top()) / b.size.height).clamp(0.2, 0.8);
                }
            }
        }
        cx.notify();
    }

    fn drag_move(&mut self, e: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if e.pressed_button == Some(MouseButton::Left) {
            self.drag_to(e.position, window.viewport_size(), cx);
        } else {
            self.end_drag();
            cx.notify();
        }
    }

    fn panel_sizes(&self, w: f32, h: f32) -> (f32, f32, f32) {
        let ticket = self.sizes.ticket.unwrap_or((w * 0.20).clamp(320., 420.)).clamp(TICKET_MIN, TICKET_MAX);
        let book = self.sizes.book.unwrap_or((w * 0.21).clamp(320., 440.)).clamp(BOOK_MIN, BOOK_MAX);
        let book = book.min(w - CHART_MIN - ticket).max(BOOK_MIN);
        let ticket = ticket.min(w - CHART_MIN - book).max(TICKET_MIN);
        let bottom = self.sizes.bottom.unwrap_or((h * 0.24).clamp(200., 320.)).clamp(BOTTOM_MIN, (h - MAIN_MIN).max(BOTTOM_MIN));
        (ticket, book, bottom)
    }

    fn reset_size(&mut self, drag: Drag) {
        match drag {
            Drag::Ticket => self.sizes.ticket = None,
            Drag::Book => self.sizes.book = None,
            Drag::Bottom => self.sizes.bottom = None,
            Drag::PaneCols => self.sizes.cols = 0.5,
            Drag::PaneRows => self.sizes.rows = 0.5,
            Drag::Pct | Drag::Leverage => {}
        }
    }

    pub fn splitter(&self, id: &'static str, drag: Drag, cx: &mut Context<Self>) -> Stateful<Div> {
        let vertical = matches!(drag, Drag::Book | Drag::Ticket | Drag::PaneCols);
        let held = self.drag == Some(drag);
        div()
            .id(id)
            .group(id)
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .map(|d| if vertical { d.w(px(7.)).cursor(CursorStyle::ResizeLeftRight) } else { d.h(px(7.)).cursor(CursorStyle::ResizeUpDown) })
            .child(
                div()
                    .map(|d| if vertical { d.w(px(2.)).h_full() } else { d.h(px(2.)).w_full() })
                    .when(held, |d| d.bg(pal().accent))
                    .group_hover(id, |s| s.bg(pal().accent)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if e.click_count >= 2 {
                        this.reset_size(drag);
                    } else {
                        this.drag = Some(drag);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    fn layout_snapshot(&self) -> layout::Saved {
        let panes = (0..self.panes.len())
            .map(|k| {
                let (log, volume) = self.panes[k].view();
                layout::SavedPane { coin: self.pane_coin(k), interval: INTERVALS[self.panes[k].interval].0.to_string(), log, volume }
            })
            .collect();
        layout::Saved { panes, active: self.active_pane, sizes: self.sizes }
    }

    fn save_layout(&mut self) {
        if self.m.coin.is_empty() {
            return;
        }
        let snapshot = self.layout_snapshot();
        if self.saved_layout.as_ref() == Some(&snapshot) {
            return;
        }
        if let Err(e) = layout::save(&self.layout_path, &snapshot) {
            self.m.notice(1, format!("could not save the window layout: {e}"));
        }
        self.saved_layout = Some(snapshot);
    }

    fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.open = None;
        if self.appearance != appearance {
            self.appearance = appearance;
            if let Err(e) = layout::save(&self.prefs_path, &layout::Prefs { appearance }) {
                self.m.notice(1, format!("could not save the appearance setting: {e}"));
            }
        }
        apply_appearance(appearance, cx);
        cx.notify();
    }

    fn appearance_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.appearance;
        div()
            .child(
                div()
                    .id("appearance")
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(pal().raised))
                    .tooltip(tip("Appearance: System, Light or Dark"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle(Popup::Appearance, window, cx)))
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_full()
                            .border_1()
                            .border_color(pal().muted)
                            .child(div().w(px(5.)).h_full().rounded_l(px(5.)).bg(pal().muted)),
                    ),
            )
            .when(self.open == Some(Popup::Appearance), |d| {
                d.child(popup(div().w(px(120.)).on_mouse_down_out(Self::dismiss(cx)).children(Appearance::ALL.into_iter().map(|option| {
                    menu_item(SharedString::from(format!("appearance-{}", option.label())), option.label(), option == current)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_appearance(option, cx)))
                }))))
            })
    }

    fn end_drag(&mut self) {
        if self.drag.take() == Some(Drag::Leverage) {
            self.ticket.request_margin_setting(&self.m);
        }
    }

    fn menu_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let quotes = self.m.market().is_some_and(|m| m.bid.is_some() || m.ask.is_some());
        let account = self.m.account.is_some();
        let conn = |label: &'static str, i: usize, healthy: bool, tooltip: &'static str| {
            let c = self.m.conn[i];
            let (dot_color, tint, text) = if !c.seen {
                (pal().muted, pal().muted, "--".to_string())
            } else if !c.up {
                let color = if c.reconnects > 0 { pal().warn } else { pal().ask };
                (color, color, if c.reconnects > 0 { "retry".into() } else { "down".into() })
            } else if c.rtt_us == 0 {
                (if healthy { pal().bid } else { pal().warn }, pal().muted, "--".into())
            } else {
                (if healthy { pal().bid } else { pal().warn }, if c.rtt_us > 250_000 { pal().warn } else { pal().text }, format!("{} ms", (c.rtt_us + 500) / 1000))
            };
            div()
                .id(label)
                .flex()
                .items_center()
                .gap_1p5()
                .child(dot(dot_color))
                .child(txt(label, pal().muted))
                .child(slot(text, tint, 56., true))
                .tooltip(tip(tooltip))
        };
        let auth = self.m.auth();
        let account_label = match auth {
            crate::model::Auth::NoKeystore => Some("Connect account"),
            crate::model::Auth::Locked | crate::model::Auth::Failed(_) => Some("Unlock account"),
            crate::model::Auth::Expired => Some("Agent expired"),
            _ => None,
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .px_3()
            .gap(px(20.))
            .bg(pal().sunken)
            .border_b_1()
            .border_color(pal().canvas)
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(txt("Hyperliquid", pal().muted))
                    .child(txt(if self.m.mainnet { "Mainnet" } else { "Testnet" }, if self.m.mainnet { pal().text } else { pal().warn })),
            )
            .child(conn("Market", 0, quotes, "The market data connection and its ping round trip. A quote is about half\nthat old when it arrives. Amber: connected, but no quotes yet."))
            .child(conn("Account", 1, account, "The account connection and its ping round trip. An order costs the whole\nround trip before its acknowledgement is back. Amber: connected, but the\naccount has not loaded yet."))
            .child(div().flex_1())
            .when(self.sizes != layout::Sizes::default(), |d| {
                d.child(
                    small_button("reset-layout", "Reset layout")
                        .tooltip(tip("Put every panel and chart split back to its default size."))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sizes = layout::Sizes::default();
                            cx.notify();
                        })),
                )
            })
            .when(self.m.session.is_some(), |d| {
                d.child(small_button("transfer-button", "Deposit / Withdraw").on_click(cx.listener(|this, _, window, cx| this.open_transfer(window, cx))))
            })
            .children(account_label.map(|label| {
                small_button("account-button", label).on_click(cx.listener(|this, _, window, cx| {
                    this.dialogs.reopen();
                    this.focus_dialog(window, cx);
                    cx.notify();
                }))
            }))
            .child(self.appearance_menu(cx))
    }
}

impl Render for Parsec {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_charts();
        let viewport = window.viewport_size();
        let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
        let (ticket_w, book_w, bottom_h) = self.panel_sizes(w, h);
        let resizing = self.drag.filter(|d| !matches!(d, Drag::Pct | Drag::Leverage));
        let menu_bar = self.menu_bar(cx);
        let strip = self.instrument_strip(window, cx);
        let chart = self.chart_panel(window, cx);
        let side = self.side_panel(book_w - PANEL_INSET, window, cx);
        let ticket = self.ticket_panel(window, cx);
        let bottom = self.bottom_panel(window, cx);
        let modal = self.modal(window, cx);
        div()
            .id("root")
            .track_focus(&self.root_focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(pal().canvas)
            .text_color(pal().text)
            .font_family(ui_font().family)
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &UseSystemAppearance, _, cx| this.set_appearance(Appearance::System, cx)))
            .on_action(cx.listener(|this, _: &UseLightAppearance, _, cx| this.set_appearance(Appearance::Light, cx)))
            .on_action(cx.listener(|this, _: &UseDarkAppearance, _, cx| this.set_appearance(Appearance::Dark, cx)))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.transfer.open {
                    this.close_transfer(window, cx);
                }
                this.open = None;
                this.ticket.cancel_margin_setting();
                this.panels.confirm_close = None;
                this.panels.confirm_all = false;
                this.panels.tpsl = None;
                for pane in &mut this.panes {
                    pane.chart.cancel_measure();
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                if this.drag.is_some() {
                    this.drag_move(e, window, cx);
                }
                let mut changed = false;
                for pane in &mut this.panes {
                    if e.pressed_button != Some(MouseButton::Left) {
                        pane.chart.release();
                    }
                    changed |= pane.chart.on_move(e.position, e.modifiers.shift);
                }
                if changed {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.end_drag();
                    for pane in &mut this.panes {
                        pane.chart.on_up();
                    }
                    cx.notify();
                }),
            )
            .child(menu_bar)
            .child(strip)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(panel().flex_1().min_w_0().child(chart))
                    .child(panel().w(px(book_w)).flex_none().child(side))
                    .child(panel().w(px(ticket_w)).flex_none().child(ticket))
                    .child(self.splitter("split-book", Drag::Book, cx).top_0().bottom_0().left(px(w - ticket_w - book_w - 3.5)))
                    .child(self.splitter("split-ticket", Drag::Ticket, cx).top_0().bottom_0().left(px(w - ticket_w - 3.5))),
            )
            .child(panel().h(px(bottom_h)).flex_none().child(bottom))
            .child(self.splitter("split-bottom", Drag::Bottom, cx).left_0().right_0().top(px(h - bottom_h - 3.5)))
            .when_some(resizing, |d, drag| {
                let vertical = matches!(drag, Drag::Book | Drag::Ticket | Drag::PaneCols);
                d.child(
                    div()
                        .id("resizing")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor(if vertical { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown })
                        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| this.drag_move(e, window, cx)))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseUpEvent, _, cx| {
                                this.end_drag();
                                cx.notify();
                            }),
                        ),
                )
            })
            .children(modal)
    }
}

impl Parsec {
    fn side_panel(&mut self, width: f32, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let body = if self.side_tab == 0 { self.book(width, window, cx).into_any_element() } else { self.trades(width, cx).into_any_element() };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(tabs(&["Order Book", "Trades"], self.side_tab, |i| {
                cx.listener(move |this, _, _, cx| {
                    this.side_tab = i;
                    cx.notify();
                })
            }))
            .child(div().flex_1().min_h_0().p_2().child(body))
    }

    fn bottom_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let labels = ["Positions", "Open Orders", "Balances", "Trade History", "Funding History", "Order History", "Status"];
        let width = f32::from(window.viewport_size().width) - PANEL_INSET;
        let body = match self.bottom_tab {
            0 => self.positions_tab(width, window, cx).into_any_element(),
            1 => self.open_orders(width, cx).into_any_element(),
            2 => self.balances().into_any_element(),
            3 => self.fills_tab(width, cx).into_any_element(),
            4 => self.funding_tab(width, cx).into_any_element(),
            5 => self.history_tab(width, cx).into_any_element(),
            _ => self.status_tab().into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(tabs(&labels, self.bottom_tab, |i| {
                cx.listener(move |this, _, _, cx| {
                    this.bottom_tab = i;
                    cx.notify();
                })
            }))
            .child(div().flex_1().min_h_0().p_2().child(body))
    }
}

fn apply_appearance(appearance: Appearance, cx: &mut App) {
    cx.set_window_appearance(appearance.forced());
    let item = |option: Appearance, action: Box<dyn Action>| MenuItem::Action { name: option.label().into(), action, os_action: None, checked: option == appearance, disabled: false };
    cx.set_menus([
        Menu::new("Parsec").items([MenuItem::action("Quit Parsec", Quit)]),
        Menu::new("View").items([MenuItem::submenu(Menu::new("Appearance").items([
            item(Appearance::System, Box::new(UseSystemAppearance)),
            item(Appearance::Light, Box::new(UseLightAppearance)),
            item(Appearance::Dark, Box::new(UseDarkAppearance)),
        ]))]),
    ]);
    if set_dark(appearance.is_dark(cx.window_appearance())) {
        cx.refresh_windows();
    }
}

fn set_dock_icon() {
    #[cfg(target_os = "macos")]
    unsafe {
        use std::ffi::{c_char, c_void};
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        let png = include_bytes!("../../assets/icon.png");
        type DataFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, usize) -> *mut c_void;
        type ObjFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type ArgFn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
        let send = objc_msgSend as unsafe extern "C" fn();
        let (data_fn, obj_fn, arg_fn): (DataFn, ObjFn, ArgFn) = (std::mem::transmute(send), std::mem::transmute(send), std::mem::transmute(send));
        let data = data_fn(objc_getClass(c"NSData".as_ptr()), sel_registerName(c"dataWithBytes:length:".as_ptr()), png.as_ptr().cast(), png.len());
        let image = arg_fn(obj_fn(objc_getClass(c"NSImage".as_ptr()), sel_registerName(c"alloc".as_ptr())), sel_registerName(c"initWithData:".as_ptr()), data);
        if !image.is_null() {
            let app = obj_fn(objc_getClass(c"NSApplication".as_ptr()), sel_registerName(c"sharedApplication".as_ptr()));
            arg_fn(app, sel_registerName(c"setApplicationIconImage:".as_ptr()), image);
        }
    }
}
