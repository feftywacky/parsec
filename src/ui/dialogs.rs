use super::Parsec;
use super::input::{InputEvent, TextInput};
use super::theme::*;
use super::widgets::*;
use crate::model::{Auth, Model, Setup};
use crate::venue::now_ms;
use gpui::*;
use std::time::Duration;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const READ_ONLY_NOTE: &str = "Dismissing leaves parsec read-only: live market data, no trading.";

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Unlock,
    Connect,
    Reset,
}

pub struct Dialogs {
    passphrase: Entity<TextInput>,
    master: Entity<TextInput>,
    new_pass: Entity<TextInput>,
    confirm: Entity<TextInput>,
    typed_mainnet: Entity<TextInput>,
    typed_reset: Entity<TextInput>,
    unlock_dismissed: bool,
    connect_dismissed: bool,
    expiry_dismissed: bool,
    unlock_attempted: bool,
    reset_open: bool,
    reset_for_expiry: bool,
    reset_error: Option<String>,
}

impl Dialogs {
    pub fn new(cx: &mut Context<Parsec>) -> Self {
        let passphrase = cx.new(|cx| TextInput::new(cx, "Passphrase", true));
        let master = cx.new(|cx| TextInput::new(cx, "0x...", true));
        let new_pass = cx.new(|cx| TextInput::new(cx, "", true));
        let confirm = cx.new(|cx| TextInput::new(cx, "", true));
        let typed_mainnet = cx.new(|cx| TextInput::new(cx, "", false));
        let typed_reset = cx.new(|cx| TextInput::new(cx, "", false));
        cx.subscribe(&passphrase, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Submitted = event {
                this.submit_unlock(cx);
            }
            cx.notify();
        })
        .detach();
        for input in [&master, &new_pass, &confirm, &typed_mainnet, &typed_reset] {
            cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        }
        Self {
            passphrase,
            master,
            new_pass,
            confirm,
            typed_mainnet,
            typed_reset,
            unlock_dismissed: false,
            connect_dismissed: false,
            expiry_dismissed: false,
            unlock_attempted: false,
            reset_open: false,
            reset_for_expiry: false,
            reset_error: None,
        }
    }

    pub fn current(&mut self, m: &Model) -> Option<Kind> {
        let auth = m.auth();
        if auth == Auth::Expired && !self.reset_open && !self.expiry_dismissed {
            self.reset_open = true;
            self.reset_for_expiry = true;
            self.reset_error = None;
        }
        if self.reset_open {
            Some(Kind::Reset)
        } else if auth == Auth::NoKeystore && !self.connect_dismissed {
            Some(Kind::Connect)
        } else if matches!(auth, Auth::Locked | Auth::Unlocking | Auth::Failed(_)) && !self.unlock_dismissed {
            Some(Kind::Unlock)
        } else {
            None
        }
    }

    pub fn first_field(&mut self, m: &Model, cx: &App) -> Option<FocusHandle> {
        let input = match self.current(m)? {
            Kind::Unlock => &self.passphrase,
            Kind::Connect => &self.master,
            Kind::Reset => &self.typed_reset,
        };
        Some(input.focus_handle(cx))
    }

    pub fn reopen(&mut self) {
        self.unlock_dismissed = false;
        self.connect_dismissed = false;
        self.expiry_dismissed = false;
    }

    pub fn after_event(&mut self, m: &Model, cx: &mut Context<Parsec>) {
        if m.session.is_some() {
            for input in [&self.passphrase, &self.master, &self.new_pass, &self.confirm, &self.typed_mainnet] {
                if !input.read(cx).text().is_empty() {
                    input.update(cx, |i, cx| i.clear(cx));
                }
            }
        }
    }

    pub fn lock(&mut self) {
        (self.unlock_dismissed, self.unlock_attempted) = (true, false);
    }

    fn wipe(&self, cx: &mut Context<Parsec>) {
        for input in [&self.passphrase, &self.master, &self.new_pass, &self.confirm, &self.typed_mainnet, &self.typed_reset] {
            input.update(cx, |i, cx| i.clear(cx));
        }
    }
}

pub fn banner(mainnet: bool, suffix: &str) -> Div {
    let tint = if mainnet { pal().ask } else { pal().warn };
    let label = txt(format!("{}{suffix}", if mainnet { "Mainnet" } else { "Testnet" }), tint);
    div().flex().child(label.h(px(22.)).px(px(8.)).flex().items_center().rounded(px(4.)).bg(tint.opacity(0.12)).text_size(px(SMALL)))
}

pub fn actions(buttons: impl IntoIterator<Item = Button>) -> Div {
    div().flex().gap(px(8.)).mt(px(6.)).children(buttons.into_iter().map(|b| b.height(36.).grow()))
}

pub fn para(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().text_color(color).whitespace_normal().child(text.into())
}

pub fn rule() -> Div {
    div().h(px(1.)).flex_none().bg(pal().border).my_1()
}

impl Parsec {
    fn submit_unlock(&mut self, cx: &mut Context<Self>) {
        let auth = self.m.auth();
        if auth == Auth::Unlocking || self.dialogs.passphrase.read(cx).text().is_empty() {
            return;
        }
        let passphrase = self.dialogs.passphrase.update(cx, |i, cx| i.take(cx));
        self.m.unlock(passphrase);
        self.dialogs.unlock_attempted = true;
        cx.notify();
    }

    fn submit_connect(&mut self, cx: &mut Context<Self>) {
        let master = self.dialogs.master.update(cx, |i, cx| i.take(cx));
        let passphrase = zeroize::Zeroizing::new(self.dialogs.new_pass.read(cx).text().to_string());
        self.m.connect(master, passphrase);
        cx.notify();
    }

    pub fn modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (title, width, body) = match self.dialogs.current(&self.m) {
            Some(Kind::Unlock) => ("Unlock Keystore", 460., self.unlock_body(cx)),
            Some(Kind::Connect) => ("Connect Account", 560., self.connect_body(cx)),
            Some(Kind::Reset) => {
                let title = if self.dialogs.reset_for_expiry { "Agent Approval Expired" } else { "Reset All Accounts" };
                (title, 560., self.reset_body(window, cx))
            }
            None => match self.transfer_modal(window, cx) {
                Some(found) => found,
                None => match self.leverage_modal(cx) {
                    Some(found) => found,
                    None => self.position_modal(window, cx)?,
                },
            },
        };
        Some(
            div()
                .id("modal")
                .absolute()
                .inset_0()
                .occlude()
                .bg(pal().scrim)
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                    if this.drag.is_some() {
                        this.drag_move(e, window, cx);
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        this.end_drag();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("modal-body")
                        .w(px(width))
                        .max_w(relative(0.95))
                        .max_h(relative(0.95))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(20.))
                        .rounded(px(12.))
                        .bg(pal().popover)
                        .border_1()
                        .border_color(pal().border)
                        .shadow_xl()
                        .child(div().text_size(px(17.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .children(body)
                        .with_animation(title, Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()), |d, t| d.opacity(t).relative().top(px(10. * (1. - t)))),
                )
                .into_any_element(),
        )
    }

    fn unlock_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let auth = self.m.auth();
        let unlocking = auth == Auth::Unlocking;
        let header = self.m.keystore_header.as_ref();
        let mut body = vec![
            banner(self.m.mainnet, " keystore").into_any_element(),
            para("Enter the passphrase for this keystore. It unlocks the agent key that signs orders; the key stays in this process and is never written anywhere.", pal().text).into_any_element(),
        ];
        if let Some(k) = header {
            body.push(txt(format!("Account: {}", k.master_address), pal().muted).into_any_element());
            let now = now_ms();
            if k.valid_until_ms > now && k.valid_until_ms - now <= 14 * DAY_MS {
                let days = (k.valid_until_ms - now) / DAY_MS;
                body.push(
                    para(format!("Agent approval expires in {days} day{}. Start fresh before then to avoid refused orders.", if days == 1 { "" } else { "s" }), pal().warn)
                        .into_any_element(),
                );
            }
        }
        body.push(rule().into_any_element());
        self.dialogs.passphrase.update(cx, |i, _| i.disabled = unlocking);
        body.push(self.dialogs.passphrase.clone().into_any_element());
        if unlocking {
            body.push(txt("Unlocking... this takes a few seconds by design.", pal().warn).into_any_element());
        } else if let (Auth::Failed(reason), true) = (&auth, self.dialogs.unlock_attempted) {
            body.push(para(if reason.is_empty() { "Could not unlock the keystore.".to_string() } else { reason.clone() }, pal().ask).into_any_element());
        }
        let can_submit = !unlocking && !self.dialogs.passphrase.read(cx).text().is_empty();
        body.push(
            actions([
                button("unlock", "Unlock", can_submit).tone(Tone::Primary).on_click(cx.listener(|this, _, _, cx| this.submit_unlock(cx))),
                button("later", "Trade later", !unlocking).on_click(cx.listener(|this, _, window, cx| {
                    this.dialogs.wipe(cx);
                    this.dialogs.unlock_dismissed = true;
                    window.focus(&this.root_focus, cx);
                    cx.notify();
                })),
                button("fresh", "Start fresh...", !unlocking)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dialogs.wipe(cx);
                        this.dialogs.reset_open = true;
                        this.dialogs.reset_for_expiry = false;
                        this.dialogs.reset_error = None;
                        window.focus(&this.dialogs.typed_reset.focus_handle(cx), cx);
                        cx.notify();
                    }))
                    .tooltip("Forgot the passphrase? Delete this keystore and approve a new agent wallet."),
            ])
            .into_any_element(),
        );
        body.push(txt(READ_ONLY_NOTE, pal().muted).into_any_element());
        body
    }

    fn connect_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mainnet = self.m.mainnet;
        let (working, message) = match &self.m.setup {
            Setup::Working(text) => (true, Some((text.clone(), pal().warn))),
            Setup::Failed(text) => (false, Some((text.clone(), pal().ask))),
            Setup::Idle => (false, None),
        };
        let d = &self.dialogs;
        for input in [&d.master, &d.new_pass, &d.confirm, &d.typed_mainnet] {
            input.update(cx, |i, _| i.disabled = working);
        }
        let (master, pass, confirm) = (d.master.read(cx).text().to_string().len(), d.new_pass.read(cx).text(), d.confirm.read(cx).text());
        let filled = master > 0 && !pass.is_empty();
        let matched = pass == confirm;
        let pass_typed = !pass.is_empty();
        let confirmed = !mainnet || d.typed_mainnet.read(cx).text() == "MAINNET";
        let status = match (message, pass_typed && !matched) {
            (Some((text, color)), _) => para(text, color),
            (None, true) => txt("Passphrases do not match.", pal().ask),
            (None, false) => para(format!("Keystore: {}", self.m.keystore.display()), pal().muted),
        };
        let can_connect = !working && filled && matched && confirmed;
        let step = |label: &'static str| txt(label, pal().text);
        let mut body = vec![
            banner(mainnet, if mainnet { " -- real funds" } else { "" }).into_any_element(),
            para("parsec does not store your wallet's key. It creates a separate agent wallet, uses your key once to approve it, and stores only the agent key, encrypted. The agent can trade this account but cannot withdraw from it.", pal().text).into_any_element(),
            rule().into_any_element(),
            step("1. Wallet private key").into_any_element(),
            txt("Signs one approval, then wiped. Never stored, never sent.", pal().muted).into_any_element(),
            d.master.clone().into_any_element(),
            step("2. Choose a keystore passphrase").into_any_element(),
            para("A new password. It encrypts the agent key on this machine, and parsec asks for it each time it starts.", pal().muted).into_any_element(),
            d.new_pass.clone().into_any_element(),
            step("3. Confirm that passphrase").into_any_element(),
            d.confirm.clone().into_any_element(),
        ];
        if mainnet {
            body.push(txt("Type MAINNET to confirm:", pal().warn).into_any_element());
            body.push(d.typed_mainnet.clone().into_any_element());
        }
        body.push(status.into_any_element());
        body.push(
            actions([
                button("connect", "Connect account", can_connect).tone(Tone::Primary).on_click(cx.listener(|this, _, _, cx| this.submit_connect(cx))),
                button("connect-later", "Later", !working).on_click(cx.listener(|this, _, window, cx| {
                    this.dialogs.wipe(cx);
                    this.dialogs.connect_dismissed = true;
                    window.focus(&this.root_focus, cx);
                    cx.notify();
                })),
            ])
            .into_any_element(),
        );
        body
    }

    fn reset_body(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mainnet = self.m.mainnet;
        let expiry = self.dialogs.reset_for_expiry;
        let mut body = vec![banner(mainnet, if mainnet { " -- real funds" } else { "" }).into_any_element()];
        if expiry {
            body.push(para("This keystore's agent wallet has passed its approval deadline. The venue no longer accepts orders signed by it, and no passphrase changes that.", pal().text).into_any_element());
            body.push(para("To trade again, approve a fresh agent wallet. That needs your wallet's key once more, for one signature, and a passphrase for the new keystore.", pal().text).into_any_element());
        } else {
            body.push(para("This deletes every keystore on this machine -- both mainnet and testnet -- and returns parsec to its first-run state.", pal().text).into_any_element());
            body.push(para("The agent keys in them are the only copies. They cannot be recovered from a passphrase, a seed phrase, or your wallet.", pal().ask).into_any_element());
        }
        body.push(para("Your funds are untouched. An agent key can trade but never withdraw, and it is separate from your wallet's key, which parsec has never stored.", pal().muted).into_any_element());
        body.push(para("This clears parsec's local copy only. The approval itself stays on file at the venue until it lapses; revoking it needs the wallet key parsec does not keep.", pal().muted).into_any_element());
        body.push(rule().into_any_element());
        let confirmed = expiry || self.dialogs.typed_reset.read(cx).text() == "RESET";
        if !expiry {
            body.push(txt("Type RESET to confirm:", pal().warn).into_any_element());
            body.push(self.dialogs.typed_reset.clone().into_any_element());
        }
        if let Some(error) = &self.dialogs.reset_error {
            body.push(para(error.clone(), pal().ask).into_any_element());
        }
        body.push(
            actions([
                button("reset", if expiry { "Approve a new agent" } else { "Delete keystores" }, confirmed).tone(if expiry { Tone::Primary } else { Tone::Danger }).on_click(cx.listener(|this, _, window, cx| {
                    match this.m.reset() {
                        Err(error) => this.dialogs.reset_error = Some(if error.is_empty() { "Could not delete the keystores.".into() } else { error }),
                        Ok(()) => {
                            this.dialogs.wipe(cx);
                            let d = &mut this.dialogs;
                            d.reset_open = false;
                            d.unlock_attempted = false;
                            d.unlock_dismissed = false;
                            d.connect_dismissed = false;
                            this.m.setup = Setup::Idle;
                            window.focus(&this.dialogs.master.focus_handle(cx), cx);
                        }
                    }
                    cx.notify();
                })),
                button("reset-cancel", if expiry { "Later" } else { "Cancel" }, true).on_click(cx.listener(|this, _, window, cx| {
                    let d = &mut this.dialogs;
                    d.expiry_dismissed |= d.reset_for_expiry;
                    d.reset_open = false;
                    d.typed_reset.update(cx, |i, cx| i.clear(cx));
                    let field = this.dialogs.first_field(&this.m, cx).unwrap_or(this.root_focus.clone());
                    window.focus(&field, cx);
                    cx.notify();
                })),
            ])
            .into_any_element(),
        );
        body.push(txt(READ_ONLY_NOTE, pal().muted).into_any_element());
        body
    }
}
