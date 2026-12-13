# Parsec

**A fast lightweight trading client for Hyperliquid perpetuals.**

One small native binary. No browser, no Electron, no web stack. Keys are kept on your machine.

![Parsec main window](assets/parsec.png)

## Getting started

You need macOS and a stable Rust toolchain.

```sh
cargo run --release                # mainnet
cargo run --release -- --testnet   # testnet
```

`--keystore=PATH` uses a keystore other than the default one in `~/.parsec`, and
`PARSEC_FONT="Family Name"` replaces the interface font.

### Connecting your account

On first launch Parsec asks you to connect an account:

1. Paste your wallet private key and pick a passphrase.
2. Parsec creates a new agent wallet and uses your key for a single signature to approve it.
3. Your key is wiped from memory right away. Only the agent key is saved, encrypted, in
   your `~/.parsec` folder (readable only by you).

After that, you unlock Parsec with your passphrase. Your main key is never stored, logged,
or passed on the command line.

## How it is built

Parsec is one Rust crate with a [GPUI](https://www.gpui.rs) interface.

| Module | Job |
|---|---|
| `venue` | WebSocket and REST, message decoding, order signing, the encrypted keystore |
| `model` | market data, positions and orders, margin, liquidation and fill estimates |
| `ui` | chart, book, ticket, positions and account dialogs |

The network runs on its own small runtime and hands events to the interface, so the screen
never waits on the network.

Signing is checked against Hyperliquid's official test vectors.

**Direct to the exchange.** Parsec connects straight to Hyperliquid's public API. No hosted
website or third party server sits between you and your orders.

## Tests

```sh
cargo test
```

## Scope

Parsec supports Hyperliquid **perpetuals only**. Spot trading and deposits/withdrawals are not
supported yet.

Parsec is another window onto the same account as the Hyperliquid web app. Orders, positions
and balances are read from the exchange, so an order placed in either one shows in both, and
it rests until it fills or you cancel it. Closing Parsec cancels nothing.
