use super::Parsec;
use super::dialogs::{banner, para, rule};
use super::input::{InputEvent, TextInput};
use super::theme::*;
use crate::num;
use crate::venue::Progress;
use crate::venue::arbitrum::eth_text;
use gpui::prelude::FluentBuilder;
use gpui::*;

pub struct TransferUi {
    pub open: bool,
    withdraw: bool,
    amount: Entity<TextInput>,
    key: Entity<TextInput>,
}

impl TransferUi {
    pub fn new(cx: &mut Context<Parsec>) -> Self {
        let amount = cx.new(|cx| TextInput::new(cx, "0.00", false));
        let key = cx.new(|cx| TextInput::new(cx, "0x...", true));
        for input in [&amount, &key] {
            cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        }
        Self { open: false, withdraw: false, amount, key }
    }
}

fn short(address: &str) -> String {
    format!("{}...{}", &address[..6], &address[address.len() - 4..])
}

impl Parsec {
    pub fn open_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer.open = true;
        if !matches!(self.m.transfer, Some(Progress::Working(_))) {
            self.m.transfer = None;
        }
        self.m.fetch_arbitrum();
        window.focus(&self.transfer.amount.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn close_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer.open = false;
        for input in [&self.transfer.amount, &self.transfer.key] {
            input.update(cx, |i, cx| i.clear(cx));
        }
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    pub fn transfer_modal(&mut self, cx: &mut Context<Self>) -> Option<(&'static str, f32, Vec<AnyElement>)> {
        if !self.transfer.open {
            return None;
        }
        let Some(session) = &self.m.session else {
            self.transfer.open = false;
            return None;
        };
        let wallet = short(&session.master_address());
        let (mainnet, withdraw) = (self.m.mainnet, self.transfer.withdraw);
        let working = matches!(self.m.transfer, Some(Progress::Working(_)));
        for input in [&self.transfer.amount, &self.transfer.key] {
            input.update(cx, |i, _| i.disabled = working);
        }
        let available = if withdraw { self.m.account.as_ref().map(|a| a.withdrawable.max(0)) } else { self.m.arbitrum.map(|(usdc, _)| usdc) };
        let typed = self.transfer.amount.read(cx).text().trim().to_string();
        let amount = num::input(&typed).filter(|a| *a > 0);
        let fee = if withdraw { num::SCALE } else { num::SCALE / 5 };
        let problem = match amount {
            _ if typed.is_empty() => None,
            None => Some("Enter an amount in USDC."),
            Some(a) if a % 100 != 0 => Some("USDC has 6 decimals."),
            Some(a) if a <= fee => Some(if withdraw { "The amount must be more than the $1 fee." } else { "The amount must be more than the 0.20 USDC fee." }),
            Some(a) if available.is_some_and(|max| a > max) => {
                Some(if withdraw { "That is more than you can withdraw." } else { "That is more than your Arbitrum wallet holds." })
            }
            _ => None,
        };
        let ready = !working && problem.is_none() && amount.is_some() && !self.transfer.key.read(cx).text().is_empty();
        let (verb, route, holdings, terms) = if withdraw {
            (
                "Withdraw",
                format!("From your perps balance to your wallet {wallet} on Arbitrum."),
                available.map_or("Withdrawable: --".into(), |v| format!("Withdrawable: {} USDC", num::fixed(v, 2, true))),
                "Hyperliquid charges a $1 fee. The USDC reaches your wallet in about 5 minutes.",
            )
        } else {
            (
                "Deposit",
                format!("From your wallet {wallet} on Arbitrum to your perps balance, through Circle's CCTP."),
                self.m.arbitrum.map_or("Reading your Arbitrum wallet...".into(), |(usdc, wei)| {
                    format!("In your wallet: {} USDC, {} ETH for gas", num::fixed(usdc, 2, true), eth_text(wei))
                }),
                "Circle keeps a 0.20 USDC forwarding fee from the amount, and gas is paid in ETH on Arbitrum. It usually arrives within a few minutes.",
            )
        };
        let status = match (problem, &self.m.transfer) {
            (Some(text), _) => Some(txt(text, pal().ask)),
            (None, Some(Progress::Working(text))) => Some(txt(text.clone(), pal().warn)),
            (None, Some(Progress::Done(text))) => Some(para(text.clone(), pal().bid)),
            (None, Some(Progress::Failed(text))) => Some(para(text.clone(), pal().ask)),
            (None, None) => None,
        };
        let max = available.map(|v| v - v % 100).filter(|v| *v > 0 && !working);
        let label = match amount.filter(|_| problem.is_none()) {
            Some(a) => format!("{verb} {} USDC", num::wire(a)),
            None => verb.to_string(),
        };
        let mut body = vec![
            banner(mainnet, if mainnet { " -- real funds" } else { "" }).into_any_element(),
            tabs(&["Deposit", "Withdraw"], withdraw as usize, |i| {
                cx.listener(move |this, _, window, cx| {
                    if !matches!(this.m.transfer, Some(Progress::Working(_))) && this.transfer.withdraw != (i == 1) {
                        this.transfer.withdraw = i == 1;
                        this.m.transfer = None;
                        this.transfer.amount.update(cx, |input, cx| input.clear(cx));
                        window.focus(&this.transfer.amount.focus_handle(cx), cx);
                    }
                    cx.notify();
                })
            })
            .into_any_element(),
            para(route, pal().text).into_any_element(),
            txt(holdings, pal().muted).into_any_element(),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(self.transfer.amount.clone()))
                .child(txt("USDC", pal().muted))
                .child(button("transfer-max", "Max", max.is_some()).w(px(56.)).when_some(max, |b, max| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.transfer.amount.update(cx, |input, cx| input.set(&num::wire(max), cx));
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            para(terms, pal().muted).into_any_element(),
            rule().into_any_element(),
            txt("Wallet private key", pal().text).into_any_element(),
            txt("Signs this one transfer, then wiped. Never stored, never sent.", pal().muted).into_any_element(),
            self.transfer.key.clone().into_any_element(),
        ];
        body.extend(status.map(IntoElement::into_any_element));
        body.push(
            div()
                .flex()
                .gap_2()
                .child(button("transfer-go", label, ready).w(px(200.)).when_some(amount.filter(|_| ready), |b, amount| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        let key = this.transfer.key.update(cx, |input, cx| input.take(cx));
                        if this.transfer.withdraw {
                            this.m.withdraw(key, amount);
                        } else {
                            this.m.deposit(key, amount);
                        }
                        cx.notify();
                    }))
                }))
                .child(button("transfer-close", "Close", true).w(px(120.)).on_click(cx.listener(|this, _, window, cx| this.close_transfer(window, cx))))
                .into_any_element(),
        );
        Some(("Deposit / Withdraw", 520., body))
    }
}
