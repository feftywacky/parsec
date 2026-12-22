<p align="center">
  <img src="assets/icon.png" width="112" alt="Parsec">
</p>

<h1 align="center">Parsec</h1>

<p align="center">A lightweight, fast desktop app for trading Hyperliquid perps.</p>

<p align="center">
  <img src="assets/parsec.png" alt="Parsec">
  <br>
  <sub>Shown with a demo account.</sub>
</p>

Parsec is written in Rust with [GPUI](https://www.gpui.rs), so it runs as a native app
instead of a browser tab. It connects directly to Hyperliquid, and your keys never leave
your computer.

## Run it

macOS and stable Rust.

```sh
cargo run --release              # mainnet
cargo run --release -- --testnet
```

To install it as an app with its icon, run `scripts/bundle-macos.sh`. It builds
`/Applications/Parsec.app`, which you can keep in the Dock.

## What's inside

- Candles from 1 second to 1 week, with volume, a measuring tool and up to four charts side
  by side.
- Order book, trades, and market or limit orders with take profit and stop loss.
- Order sizes in USDC by default, with one click to switch to the coin. Cross or isolated
  margin and leverage sit at the top of the order panel.
- A ticker with your favorite coins and their 24h change. Star a coin to add it.
- Deposits and withdrawals between your Arbitrum wallet and Hyperliquid.
- Dark and light mode, switched from the top bar.

## Your keys

On first launch you paste your wallet key once. Parsec uses it to approve a fresh agent
wallet, then forgets it. Only the agent key is saved, encrypted with your passphrase, in
`~/.parsec`.

The agent can trade but can't move money out. Each deposit or withdrawal asks for your wallet
key again, signs that one transfer with it, and wipes it.

## Deposits and withdrawals

- **Deposit** sends native USDC from Arbitrum through Circle's CCTP. Circle keeps 0.20 USDC,
  and you need a little ETH on Arbitrum for gas.
- **Withdraw** sends USDC back to the same wallet on Arbitrum in about 5 minutes. Hyperliquid
  charges $1.

## Notes

- Perps only for now.
- It's the same account you see on the Hyperliquid site. Orders placed in one show up in
  the other, and they stay open after you close Parsec.
- `--keystore=PATH` points at a different keystore.
