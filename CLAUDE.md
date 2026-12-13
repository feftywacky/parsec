# Parsec

## Comments

Do not write comments unless they touch core architecture (threading model, the fixed-point
number representation, signing and key-custody invariants). No doc comments on ordinary
functions, no restating what the code does, no change logs in comments.

## Build and test

```sh
cargo run --release            # mainnet
cargo run --release -- --testnet
cargo test
```
