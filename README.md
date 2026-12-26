<p align="center">
  <img src="assets/icon.png" width="112" alt="Parsec">
</p>

<h1 align="center">Parsec</h1>

<p align="center">A lightweight, fast desktop app for trading Hyperliquid perps.</p>

<p align="center">
  <img src="assets/parsec.png" alt="Parsec">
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
