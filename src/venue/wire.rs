use crate::num;
use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn dec<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(Dec::deserialize(d)?.0)
}

fn dec2<'de, D: Deserializer<'de>>(d: D) -> Result<[i64; 2], D::Error> {
    let [a, b] = <[Dec; 2]>::deserialize(d)?;
    Ok([a.0, b.0])
}

pub fn scaled(value: &Value) -> i64 {
    Dec::deserialize(value).map_or(0, |d| d.0)
}

struct Dec(i64);

impl<'de> Deserialize<'de> for Dec {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Dec;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a decimal")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Dec, E> {
                Ok(Dec(num::scaled(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Dec, E> {
                Ok(Dec(v.saturating_mul(num::SCALE)))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Dec, E> {
                Ok(Dec((v.min(i64::MAX as u64) as i64).saturating_mul(num::SCALE)))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Dec, E> {
                Ok(Dec(num::scaled(&v.to_string())))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Dec, E> {
                Ok(Dec(0))
            }
            fn visit_none<E: de::Error>(self) -> Result<Dec, E> {
                Ok(Dec(0))
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Dec, D::Error> {
                Dec::deserialize(d)
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Serialize)]
pub struct Limit {
    pub tif: &'static str,
}

#[derive(Serialize)]
pub struct Trigger {
    #[serde(rename = "isMarket")]
    pub is_market: bool,
    #[serde(rename = "triggerPx")]
    pub trigger_px: String,
    pub tpsl: &'static str,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum OrderType {
    Limit { limit: Limit },
    Trigger { trigger: Trigger },
}

#[derive(Serialize)]
pub struct OrderWire {
    pub a: u32,
    pub b: bool,
    pub p: String,
    pub s: String,
    pub r: bool,
    pub t: OrderType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c: Option<String>,
}

impl OrderWire {
    pub fn limit(asset: u32, is_buy: bool, px: i64, sz: i64, reduce_only: bool, tif: &'static str) -> Self {
        let t = OrderType::Limit { limit: Limit { tif } };
        Self { a: asset, b: is_buy, p: num::wire(px), s: num::wire(sz), r: reduce_only, t, c: None }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn trigger(asset: u32, is_buy: bool, px: i64, trigger_px: i64, sz: i64, is_market: bool, tp: bool) -> Self {
        let trigger = Trigger { is_market, trigger_px: num::wire(trigger_px), tpsl: if tp { "tp" } else { "sl" } };
        Self { a: asset, b: is_buy, p: num::wire(px), s: num::wire(sz), r: true, t: OrderType::Trigger { trigger }, c: None }
    }
}

#[derive(Serialize)]
pub struct OrderAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub orders: Vec<OrderWire>,
    pub grouping: &'static str,
}

#[derive(Serialize)]
pub struct Cancel {
    pub a: u32,
    pub o: u64,
}

#[derive(Serialize)]
pub struct CancelAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub cancels: Vec<Cancel>,
}

#[derive(Serialize)]
pub struct LeverageAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    pub asset: u32,
    #[serde(rename = "isCross")]
    pub is_cross: bool,
    pub leverage: u32,
}

#[derive(Serialize)]
pub struct ApproveAgentAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    #[serde(rename = "hyperliquidChain")]
    pub hyperliquid_chain: &'static str,
    #[serde(rename = "signatureChainId")]
    pub signature_chain_id: String,
    #[serde(rename = "agentAddress")]
    pub agent_address: String,
    #[serde(rename = "agentName")]
    pub agent_name: String,
    pub nonce: u64,
}

#[derive(Serialize)]
pub struct WithdrawAction {
    #[serde(rename = "type")]
    pub typ: &'static str,
    #[serde(rename = "hyperliquidChain")]
    pub hyperliquid_chain: &'static str,
    #[serde(rename = "signatureChainId")]
    pub signature_chain_id: String,
    pub destination: String,
    pub amount: String,
    pub time: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInfo {
    pub name: String,
    pub sz_decimals: u8,
    pub max_leverage: u32,
    #[serde(default)]
    pub is_delisted: bool,
    #[serde(default)]
    pub only_isolated: bool,
    #[serde(default)]
    pub margin_mode: Option<String>,
}

impl AssetInfo {
    pub fn isolated_only(&self) -> bool {
        self.only_isolated || matches!(self.margin_mode.as_deref(), Some("strictIsolated" | "noCross"))
    }
}

#[derive(Deserialize)]
pub struct Meta {
    pub universe: Vec<AssetInfo>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub px: i64,
    pub sz: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Candle {
    #[serde(rename = "t")]
    pub open_ms: u64,
    #[serde(deserialize_with = "dec")]
    pub o: i64,
    #[serde(deserialize_with = "dec")]
    pub h: i64,
    #[serde(deserialize_with = "dec")]
    pub l: i64,
    #[serde(deserialize_with = "dec")]
    pub c: i64,
    #[serde(deserialize_with = "dec")]
    pub v: i64,
    #[serde(default)]
    pub n: u32,
}

#[derive(Clone, Debug)]
pub struct Trade {
    pub coin: String,
    pub px: i64,
    pub sz: i64,
    pub time: u64,
    pub tid: u64,
    pub buy: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetCtx {
    #[serde(default, deserialize_with = "dec")]
    pub mark_px: i64,
    #[serde(default, deserialize_with = "dec")]
    pub oracle_px: i64,
    #[serde(default, deserialize_with = "dec")]
    pub prev_day_px: i64,
    #[serde(default, deserialize_with = "dec")]
    pub day_ntl_vlm: i64,
    #[serde(default, deserialize_with = "dec")]
    pub open_interest: i64,
    #[serde(default, deserialize_with = "dec")]
    pub funding: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Leverage {
    #[serde(rename = "type")]
    pub kind: String,
    pub value: u32,
}

impl Leverage {
    pub fn is_cross(&self) -> bool {
        self.kind == "cross"
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CumFunding {
    #[serde(deserialize_with = "dec")]
    pub since_open: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub coin: String,
    pub cum_funding: CumFunding,
    #[serde(default, deserialize_with = "dec")]
    pub entry_px: i64,
    pub leverage: Leverage,
    #[serde(default, deserialize_with = "dec")]
    pub liquidation_px: i64,
    #[serde(deserialize_with = "dec")]
    pub margin_used: i64,
    #[serde(deserialize_with = "dec")]
    pub position_value: i64,
    #[serde(deserialize_with = "dec")]
    pub return_on_equity: i64,
    #[serde(deserialize_with = "dec")]
    pub szi: i64,
    #[serde(deserialize_with = "dec")]
    pub unrealized_pnl: i64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AssetPosition {
    pub position: Position,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginSummary {
    #[serde(deserialize_with = "dec")]
    pub account_value: i64,
    #[serde(deserialize_with = "dec")]
    pub total_margin_used: i64,
    #[serde(deserialize_with = "dec")]
    pub total_ntl_pos: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clearinghouse {
    pub asset_positions: Vec<AssetPosition>,
    #[serde(deserialize_with = "dec")]
    pub cross_maintenance_margin_used: i64,
    pub cross_margin_summary: MarginSummary,
    pub margin_summary: MarginSummary,
    pub time: u64,
    #[serde(deserialize_with = "dec")]
    pub withdrawable: i64,
}

#[derive(Deserialize)]
pub struct SpotBalance {
    pub coin: String,
    #[serde(deserialize_with = "dec")]
    pub total: i64,
    #[serde(deserialize_with = "dec")]
    pub hold: i64,
}

#[derive(Deserialize)]
pub struct SpotState {
    pub balances: Vec<SpotBalance>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unknown,
    Open,
    Filled,
    Canceled,
    Triggered,
    Rejected,
    MarginCanceled,
}

impl Status {
    pub fn parse(status: &str) -> Self {
        match status {
            "open" => Self::Open,
            "filled" => Self::Filled,
            "triggered" => Self::Triggered,
            "marginCanceled" => Self::MarginCanceled,
            s if s == "canceled" || s.ends_with("Canceled") || s.ends_with("Cancel") => Self::Canceled,
            s if s == "rejected" || s.ends_with("Rejected") => Self::Rejected,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    pub coin: String,
    pub side: String,
    #[serde(deserialize_with = "dec")]
    pub limit_px: i64,
    #[serde(deserialize_with = "dec")]
    pub sz: i64,
    pub oid: u64,
    pub timestamp: u64,
    #[serde(default)]
    pub is_trigger: bool,
    #[serde(default, deserialize_with = "dec")]
    pub trigger_px: i64,
    #[serde(default)]
    pub reduce_only: bool,
    #[serde(default)]
    pub order_type: String,
    #[serde(default, deserialize_with = "dec")]
    pub orig_sz: i64,
    #[serde(skip)]
    pub status: Status,
    #[serde(skip)]
    pub err: String,
}

impl Order {
    pub fn is_buy(&self) -> bool {
        self.side == "B"
    }

    pub fn is_tp(&self) -> bool {
        self.is_trigger && self.order_type.contains("Take Profit")
    }

    pub fn is_market_trigger(&self) -> bool {
        self.is_trigger && self.order_type.ends_with("Market")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusRow {
    pub order: Order,
    pub status: String,
    #[serde(default)]
    pub status_timestamp: u64,
}

impl StatusRow {
    pub fn into_order(self, use_status_time: bool) -> Order {
        let mut order = self.order;
        order.status = Status::parse(&self.status);
        if use_status_time {
            order.timestamp = self.status_timestamp;
        }
        order
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    #[serde(deserialize_with = "dec")]
    pub closed_pnl: i64,
    pub coin: String,
    pub crossed: bool,
    pub dir: String,
    pub oid: u64,
    #[serde(deserialize_with = "dec")]
    pub px: i64,
    pub side: String,
    #[serde(deserialize_with = "dec")]
    pub sz: i64,
    pub time: u64,
    #[serde(deserialize_with = "dec")]
    pub fee: i64,
    pub tid: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Funding {
    #[serde(default)]
    pub time: u64,
    pub coin: String,
    #[serde(deserialize_with = "dec")]
    pub usdc: i64,
    #[serde(deserialize_with = "dec")]
    pub szi: i64,
    #[serde(deserialize_with = "dec")]
    pub funding_rate: i64,
}

pub fn funding_rows(rows: &[Value]) -> Vec<Funding> {
    rows.iter()
        .filter_map(|row| {
            let mut funding = Funding::deserialize(row.get("delta").unwrap_or(row)).ok()?;
            if let Some(time) = row.get("time").and_then(Value::as_u64) {
                funding.time = time;
            }
            Some(funding)
        })
        .collect()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetData {
    pub leverage: Leverage,
    #[serde(deserialize_with = "dec2")]
    pub max_trade_szs: [i64; 2],
    #[serde(deserialize_with = "dec2")]
    pub available_to_trade: [i64; 2],
    #[serde(deserialize_with = "dec")]
    pub mark_px: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fees {
    #[serde(rename = "userAddRate", deserialize_with = "dec")]
    pub maker: i64,
    #[serde(rename = "userCrossRate", deserialize_with = "dec")]
    pub taker: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimit {
    pub n_requests_used: i64,
    pub n_requests_cap: i64,
    #[serde(default)]
    pub n_requests_surplus: i64,
}

impl RateLimit {
    pub fn remaining(&self) -> i64 {
        self.n_requests_cap - self.n_requests_used + self.n_requests_surplus
    }
}

pub fn refusal(response: &Value) -> Option<&str> {
    (response.get("status").and_then(Value::as_str) == Some("err"))
        .then(|| response.get("response").and_then(Value::as_str).unwrap_or("request rejected"))
}

pub fn errors(response: &Value, expected: usize) -> Vec<Option<String>> {
    let data = response.pointer("/response/data").unwrap_or(&Value::Null);
    let whole = refusal(response).or_else(|| data.pointer("/status/error").and_then(Value::as_str));
    match (whole, data.get("statuses").and_then(Value::as_array)) {
        (Some(reason), _) => vec![Some(reason.to_string()); expected],
        (None, Some(statuses)) => statuses
            .iter()
            .map(|status| {
                let fine = status.get("resting").is_some()
                    || status.get("filled").is_some()
                    || matches!(status.as_str(), Some("waitingForFill" | "waitingForTrigger" | "success"));
                (!fine).then(|| status.get("error").and_then(Value::as_str).unwrap_or("unrecognized status").to_string())
            })
            .collect(),
        (None, None) => vec![None; expected],
    }
}
