use super::now_ms;
use super::sign::{self, Authorization, keccak, word};
use k256::ecdsa::SigningKey;
use rand_core::{OsRng, RngCore};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct Chain {
    pub id: u64,
    pub rpc: &'static str,
    pub fees: &'static str,
    pub usdc: [u8; 20],
    pub extension: [u8; 20],
    pub forwarder: [u8; 20],
}

pub const MAINNET: Chain = Chain {
    id: 42161,
    rpc: "https://arb1.arbitrum.io/rpc",
    fees: "https://iris-api.circle.com",
    usdc: address("af88d065e77c8cC2239327C5EDb3A432268e5831"),
    extension: address("A95d9c1F655341597C94393fDdc30cf3c08E4fcE"),
    forwarder: address("b21D281DEdb17AE5B501F6AA8256fe38C4e45757"),
};

pub const TESTNET: Chain = Chain {
    id: 421614,
    rpc: "https://sepolia-rollup.arbitrum.io/rpc",
    fees: "https://iris-api-sandbox.circle.com",
    usdc: address("75faf114eafb1BDbe2F0316DF893fd58CE46AA4d"),
    extension: address("8E4e3d0E95C1bEC4F3eC7F69aa48473E0Ab6eB8D"),
    forwarder: address("02e39ECb8368b41bF68FF99ff351aC9864e5E2a2"),
};

const HYPEREVM_DOMAIN: u64 = 19;
const FAST_TRANSFER: u64 = 1000;
const FEE_CEILING: u64 = 2_000_000;
const CONFIRM_FOR: Duration = Duration::from_secs(120);

const fn address(text: &str) -> [u8; 20] {
    const fn nibble(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => panic!("not a hex digit"),
        }
    }
    let b = text.as_bytes();
    let mut out = [0u8; 20];
    let mut i = 0;
    while i < 20 {
        out[i] = nibble(b[2 * i]) << 4 | nibble(b[2 * i + 1]);
        i += 1;
    }
    out
}

fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

fn selector(signature: &str) -> [u8; 4] {
    keccak(signature.as_bytes())[..4].try_into().expect("4 bytes")
}

fn uint(value: u64) -> [u8; 32] {
    word(&value.to_be_bytes())
}

pub fn usdc_text(units: u64) -> String {
    crate::num::wire(units as i64 * 100)
}

pub fn eth_text(wei: u128) -> String {
    let digits = if wei > 0 && wei < 10_000_000_000_000 { 8 } else { 5 };
    format!("{:.digits$}", wei as f64 / 1e18)
}

async fn call(http: &reqwest::Client, chain: &Chain, method: &str, params: Value) -> Result<Value, String> {
    ask(http, chain, method, params).await?
}

async fn ask(http: &reqwest::Client, chain: &Chain, method: &str, params: Value) -> Result<Result<Value, String>, String> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let response = http.post(chain.rpc).json(&body).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("Arbitrum: {e}"))?;
    let reply: Value = response.json().await.map_err(|e| format!("Arbitrum: {e}"))?;
    Ok(match reply.get("error") {
        Some(error) => Err(error["message"].as_str().unwrap_or("request failed").to_string()),
        None => Ok(reply["result"].clone()),
    })
}

fn quantity(value: &Value) -> Result<u128, String> {
    let text = value.as_str().unwrap_or_default();
    u128::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16).map_err(|_| format!("Arbitrum: unexpected reply {value}"))
}

pub async fn balances(http: &reqwest::Client, chain: &Chain, owner: &[u8; 20]) -> Result<(u64, u128), String> {
    let data = [&selector("balanceOf(address)")[..], &word(owner)].concat();
    let usdc = quantity(&call(http, chain, "eth_call", json!([{"to": hex0x(&chain.usdc), "data": hex0x(&data)}, "latest"])).await?)?;
    let wei = quantity(&call(http, chain, "eth_getBalance", json!([hex0x(owner), "latest"])).await?)?;
    Ok((u64::try_from(usdc).map_err(|_| "Arbitrum: USDC balance out of range")?, wei))
}

async fn fee(http: &reqwest::Client, chain: &Chain, amount: u64) -> Result<u64, String> {
    let url = format!("{}/v2/burn/USDC/fees/3/{HYPEREVM_DOMAIN}?forward=true&hyperCoreDeposit=true", chain.fees);
    let response = http.get(url).send().await.and_then(|r| r.error_for_status()).map_err(|e| format!("Circle fee quote: {e}"))?;
    let quotes: Value = response.json().await.map_err(|e| format!("Circle fee quote: {e}"))?;
    let quote = quotes.as_array().into_iter().flatten().find(|q| q["finalityThreshold"] == FAST_TRANSFER).ok_or("Circle's fee quote has no Fast Transfer tier")?;
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok());
    let bps = number(&quote["minimumFee"]).ok_or("Circle's fee quote has no minimum fee")?;
    let forward = number(&quote["forwardFee"]["high"]).ok_or("Circle's fee quote has no forwarding fee")?;
    Ok((amount as f64 * bps / 10_000.).ceil() as u64 + forward.ceil() as u64)
}

pub fn forward_hook(recipient: &[u8; 20]) -> Vec<u8> {
    let mut hook = b"cctp-forward".to_vec();
    hook.resize(24, 0);
    hook.extend_from_slice(&0u32.to_be_bytes());
    hook.extend_from_slice(&24u32.to_be_bytes());
    hook.extend_from_slice(recipient);
    hook.extend_from_slice(&0u32.to_be_bytes());
    hook
}

pub struct DepositAuth<'a> {
    pub amount: u64,
    pub valid_after: u64,
    pub valid_before: u64,
    pub nonce: [u8; 32],
    pub signature: [u8; 65],
    pub max_fee: u64,
    pub recipient: &'a [u8; 20],
}

/// Circle mints the burned USDC to its CctpForwarder on HyperEVM, which credits the HyperCore
/// account named in the hook. Mint recipient and caller must both be the forwarder, or the USDC
/// is stranded for good.
pub fn deposit_call(chain: &Chain, d: &DepositAuth) -> Vec<u8> {
    let forwarder = word(&chain.forwarder);
    let hook = forward_hook(d.recipient);
    let mut data = selector(
        "batchDepositForBurnWithAuth((uint256,uint256,uint256,bytes32,uint8,bytes32,bytes32),(uint256,uint32,bytes32,bytes32,uint256,uint32,bytes))",
    )
    .to_vec();
    let words = [
        uint(d.amount),
        uint(d.valid_after),
        uint(d.valid_before),
        d.nonce,
        uint(d.signature[64].into()),
        d.signature[..32].try_into().expect("r"),
        d.signature[32..64].try_into().expect("s"),
        uint(8 * 32),
        uint(d.amount),
        uint(HYPEREVM_DOMAIN),
        forwarder,
        forwarder,
        uint(d.max_fee),
        uint(FAST_TRANSFER),
        uint(7 * 32),
        uint(hook.len() as u64),
    ];
    for w in words {
        data.extend_from_slice(&w);
    }
    data.extend_from_slice(&hook);
    data.resize(data.len() + hook.len().next_multiple_of(32) - hook.len(), 0);
    data
}

pub struct Tx {
    pub nonce: u64,
    pub max_fee: u128,
    pub gas: u64,
    pub to: [u8; 20],
    pub data: Vec<u8>,
}

fn trim(bytes: &[u8]) -> &[u8] {
    &bytes[bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len())..]
}

fn rlp_header(out: &mut Vec<u8>, len: usize, base: u8) {
    if len < 56 {
        out.push(base + len as u8);
    } else {
        let size = len.to_be_bytes();
        let size = trim(&size);
        out.push(base + 55 + size.len() as u8);
        out.extend_from_slice(size);
    }
}

fn rlp_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() == 1 && bytes[0] < 0x80 {
        out.push(bytes[0]);
    } else {
        rlp_header(out, bytes.len(), 0x80);
        out.extend_from_slice(bytes);
    }
}

fn rlp_uint(out: &mut Vec<u8>, value: u128) {
    rlp_bytes(out, trim(&value.to_be_bytes()));
}

fn encode(chain_id: u64, tx: &Tx, signature: Option<&[u8; 65]>) -> Vec<u8> {
    let mut fields = Vec::new();
    for value in [chain_id.into(), tx.nonce.into(), 0, tx.max_fee, tx.gas.into()] {
        rlp_uint(&mut fields, value);
    }
    rlp_bytes(&mut fields, &tx.to);
    rlp_uint(&mut fields, 0);
    rlp_bytes(&mut fields, &tx.data);
    fields.push(0xc0);
    if let Some(sig) = signature {
        rlp_uint(&mut fields, (sig[64] - 27).into());
        rlp_bytes(&mut fields, trim(&sig[..32]));
        rlp_bytes(&mut fields, trim(&sig[32..64]));
    }
    let mut out = vec![0x02];
    rlp_header(&mut out, fields.len(), 0xc0);
    out.extend(fields);
    out
}

pub fn signing_hash(chain_id: u64, tx: &Tx) -> [u8; 32] {
    keccak(&encode(chain_id, tx, None))
}

pub fn sign_tx(chain_id: u64, key: &SigningKey, tx: &Tx) -> Vec<u8> {
    encode(chain_id, tx, Some(&sign::sign_digest(key, &signing_hash(chain_id, tx))))
}

pub async fn deposit(http: &reqwest::Client, chain: &Chain, key: SigningKey, recipient: [u8; 20], amount: u64, report: impl Fn(&str)) -> Result<String, String> {
    let from = sign::address_of(key.verifying_key());
    report("Checking your Arbitrum wallet...");
    let id = quantity(&call(http, chain, "eth_chainId", json!([])).await?)?;
    if id != u128::from(chain.id) {
        return Err(format!("The Arbitrum endpoint is on chain {id}, expected {}", chain.id));
    }
    let (usdc, wei) = balances(http, chain, &from).await?;
    if usdc < amount {
        return Err(format!("Your Arbitrum wallet holds {} USDC.", usdc_text(usdc)));
    }
    let max_fee = fee(http, chain, amount).await?;
    if max_fee > FEE_CEILING || max_fee >= amount {
        return Err(format!("Circle quotes a {} USDC fee for this deposit, so nothing was sent.", usdc_text(max_fee)));
    }
    let now = now_ms() / 1000;
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    let (valid_after, valid_before) = (now - 3600, now + 3600);
    let authorization =
        Authorization { chain_id: chain.id, token: &chain.usdc, from: &from, to: &chain.extension, value: amount, valid_after, valid_before, nonce: &nonce };
    let signature = sign::sign_digest(&key, &sign::receive_authorization_digest(&authorization));
    let data = deposit_call(chain, &DepositAuth { amount, valid_after, valid_before, nonce, signature, max_fee, recipient: &recipient });

    report("Simulating the deposit...");
    let simulated = json!([{"from": hex0x(&from), "to": hex0x(&chain.extension), "data": hex0x(&data)}]);
    let gas = quantity(&call(http, chain, "eth_estimateGas", simulated).await.map_err(|e| format!("The deposit would fail on Arbitrum: {e}"))?)? * 12 / 10;
    let price = quantity(&call(http, chain, "eth_gasPrice", json!([])).await?)? * 2;
    if wei < gas * price {
        return Err(format!("Not enough ETH on Arbitrum for gas: about {} ETH is needed.", eth_text(gas * price)));
    }
    let count = quantity(&call(http, chain, "eth_getTransactionCount", json!([hex0x(&from), "pending"])).await?)?;
    let tx = Tx { nonce: count as u64, max_fee: price, gas: gas as u64, to: chain.extension, data };
    let raw = sign_tx(chain.id, &key, &tx);
    drop(key);
    let hash = hex0x(&keccak(&raw));

    report("Sending the deposit...");
    if let Ok(Err(reason)) = ask(http, chain, "eth_sendRawTransaction", json!([hex0x(&raw)])).await {
        if !reason.contains("already known") {
            return Err(format!("Arbitrum refused the deposit, so nothing was sent: {reason}"));
        }
    }
    report("Waiting for Arbitrum to confirm...");
    let sent = Instant::now();
    while sent.elapsed() < CONFIRM_FOR {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Ok(receipt) = call(http, chain, "eth_getTransactionReceipt", json!([hash])).await else { continue };
        if !receipt.is_null() {
            return if receipt["status"] == "0x1" { Ok(hash) } else { Err(format!("The deposit transaction {hash} failed on Arbitrum.")) };
        }
    }
    Err(format!("Arbitrum has not confirmed the deposit yet. It may still go through, so look up {hash} before trying again."))
}
