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

## Notes

- Perps only for now. USDC moves between Arbitrum and Hyperliquid from inside the app.
- It's the same account you see on the Hyperliquid site. Orders placed in one show up in
  the other, and they stay open after you close Parsec.
- `--keystore=PATH` points at a different keystore.
