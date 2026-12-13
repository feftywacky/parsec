//! Serde models for the `POST /info` responses parsec reads. Only the fields actually used are
//! declared (serde ignores the rest), and numbers stay decimal strings until
//! `codec::decimal` scales them.
use serde::Deserialize;

/// One `meta.universe[]` entry. Its array index is the asset id.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UniverseEntry {
    pub name: String,
    pub sz_decimals: u8,
    pub max_leverage: u32,
    #[serde(default)]
    pub is_delisted: bool,
    /// Deprecated by the venue in favour of `marginMode`; either can rule out cross margin.
    #[serde(default)]
    pub only_isolated: bool,
    #[serde(default)]
    pub margin_mode: Option<String>,
}

impl UniverseEntry {
    /// True when the market cannot be traded on cross margin.
    pub fn isolated_only(&self) -> bool {
        self.only_isolated || matches!(self.margin_mode.as_deref(), Some("strictIsolated" | "noCross"))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Meta {
    pub universe: Vec<UniverseEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Candle {
    #[serde(rename = "t")]
    pub open_ms: u64,
    #[serde(rename = "T")]
    pub close_ms: u64,
    #[serde(rename = "i")]
    pub interval: String,
    #[serde(rename = "o")]
    pub open: String,
    #[serde(rename = "c")]
    pub close: String,
    #[serde(rename = "h")]
    pub high: String,
    #[serde(rename = "l")]
    pub low: String,
    #[serde(rename = "v")]
    pub volume: String,
    #[serde(rename = "n")]
    pub trade_count: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CumFunding {
    pub since_open: String,
}

/// `type` is "cross" or "isolated".
#[derive(Debug, Clone, Deserialize)]
pub struct Leverage {
    #[serde(rename = "type")]
    pub kind: String,
    pub value: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub coin: String,
    pub cum_funding: CumFunding,
    pub entry_px: Option<String>,
    pub leverage: Leverage,
    pub liquidation_px: Option<String>,
    pub margin_used: String,
    pub position_value: String,
    pub return_on_equity: String,
    pub szi: String,
    pub unrealized_pnl: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AssetPosition {
    pub position: Position,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarginSummary {
    pub account_value: String,
    pub total_margin_used: String,
    pub total_ntl_pos: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearinghouseState {
    pub asset_positions: Vec<AssetPosition>,
    pub cross_maintenance_margin_used: String,
    pub cross_margin_summary: MarginSummary,
    pub margin_summary: MarginSummary,
    pub time: u64,
    pub withdrawable: String,
}

/// One `spotClearinghouseState` balance. Outcome-market rows carry no `token`, which is why
/// that field is not modelled: requiring it would fail the whole decode.
#[derive(Debug, Clone, Deserialize)]
pub struct SpotBalance {
    pub coin: String,
    pub total: String,
    pub hold: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpotClearinghouseState {
    pub balances: Vec<SpotBalance>,
}

/// The order shape shared by `frontendOpenOrders` and `historicalOrders[].order`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    pub coin: String,
    pub side: String,
    pub limit_px: String,
    pub sz: String,
    pub oid: u64,
    pub timestamp: u64,
    #[serde(default)]
    pub is_trigger: bool,
    #[serde(default)]
    pub trigger_px: String,
    #[serde(default)]
    pub reduce_only: bool,
    #[serde(default)]
    pub order_type: String,
    #[serde(default)]
    pub orig_sz: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoricalOrder {
    pub order: Order,
    pub status: String,
    pub status_timestamp: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    pub closed_pnl: String,
    pub coin: String,
    pub crossed: bool,
    pub dir: String,
    pub oid: u64,
    pub px: String,
    pub side: String,
    pub sz: String,
    pub time: u64,
    /// Already includes any builder fee.
    pub fee: String,
    pub tid: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FundingDelta {
    pub coin: String,
    pub funding_rate: String,
    pub szi: String,
    pub usdc: String,
    #[serde(default)]
    pub n_samples: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FundingEntry {
    pub delta: FundingDelta,
    pub time: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAssetData {
    pub leverage: Leverage,
    pub max_trade_szs: [String; 2],
    pub available_to_trade: [String; 2],
    pub mark_px: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserFees {
    pub user_cross_rate: String,
    pub user_add_rate: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRateLimit {
    pub n_requests_used: i64,
    pub n_requests_cap: i64,
    #[serde(default)]
    pub n_requests_surplus: i64,
}

impl UserRateLimit {
    /// Actions left before the address is throttled. `used` and `surplus` are each floored at
    /// zero by the venue, so exactly one of them carries the offset from the cap.
    pub fn remaining(&self) -> i64 {
        self.n_requests_cap - self.n_requests_used + self.n_requests_surplus
    }
}

/// Maps a venue order status to `PC_ORD_*`. The venue keeps adding `...Canceled` and
/// `...Rejected` reasons, so those are matched by suffix rather than listed.
pub fn order_status_code(status: &str) -> u16 {
    use crate::ffi::types::*;
    match status {
        "open" => PC_ORD_OPEN,
        "filled" => PC_ORD_FILLED,
        "triggered" => PC_ORD_TRIGGERED,
        "marginCanceled" => PC_ORD_MARGIN_CANCELED,
        // e.g. "scheduledCancel": a cancel-all the account scheduled from another client.
        s if s == "canceled" || s.ends_with("Canceled") || s.ends_with("Cancel") => PC_ORD_CANCELED,
        s if s == "rejected" || s.ends_with("Rejected") => PC_ORD_REJECTED,
        _ => PC_ORD_UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decimal::scaled;
    use crate::ffi::types::*;

    fn fixture(name: &str) -> String {
        let path = format!("{}/../tests/fixtures/info/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
    }

    #[test]
    fn meta_and_candle_fixtures_decode() {
        let meta: Meta = serde_json::from_str(&fixture("meta.json")).unwrap();
        let btc = meta.universe.iter().find(|u| u.name == "BTC").unwrap();
        assert_eq!((btc.sz_decimals, btc.max_leverage, btc.is_delisted), (5, 40, false));
        assert!(meta.universe.iter().any(|u| u.is_delisted));
        let isolated: Vec<&str> =
            meta.universe.iter().filter(|u| u.isolated_only()).map(|u| u.name.as_str()).collect();
        assert_eq!(isolated, ["UNIBOT", "HYPE"]);
        // The newer field alone is enough.
        let entry: UniverseEntry = serde_json::from_str(
            r#"{"name":"X","szDecimals":1,"maxLeverage":3,"marginMode":"noCross"}"#,
        )
        .unwrap();
        assert!(entry.isolated_only() && !entry.is_delisted);

        let candles: Vec<Candle> = serde_json::from_str(&fixture("candles.json")).unwrap();
        assert_eq!(candles[0].interval, "1m");
        assert_eq!(scaled(&candles[0].open), 7_279_400_000_000);
    }

    #[test]
    fn clearinghouse_state_decodes_the_documented_shape() {
        let state: ClearinghouseState = serde_json::from_str(
            r#"{"assetPositions":[{"position":{"coin":"ETH",
                 "cumFunding":{"allTime":"514.085417","sinceChange":"0.0","sinceOpen":"0.0"},
                 "entryPx":"2986.3","leverage":{"rawUsd":"-95.059824","type":"isolated","value":20},
                 "liquidationPx":"2866.26936529","marginUsed":"4.967826","maxLeverage":50,
                 "positionValue":"100.02765","returnOnEquity":"-0.0026789","szi":"0.0335",
                 "unrealizedPnl":"-0.0134"},"type":"oneWay"}],
               "crossMaintenanceMarginUsed":"0.0",
               "crossMarginSummary":{"accountValue":"13104.514502","totalMarginUsed":"0.0",
                                     "totalNtlPos":"0.0","totalRawUsd":"13104.514502"},
               "marginSummary":{"accountValue":"13109.482328","totalMarginUsed":"4.967826",
                                "totalNtlPos":"100.02765","totalRawUsd":"13009.454678"},
               "time":1708622398623,"withdrawable":"13104.514502"}"#,
        )
        .unwrap();
        let position = &state.asset_positions[0].position;
        assert_eq!((position.coin.as_str(), position.leverage.kind.as_str()), ("ETH", "isolated"));
    }

    #[test]
    fn spot_state_tolerates_rows_without_a_token_id() {
        let state: SpotClearinghouseState = serde_json::from_str(
            r#"{"balances":[
                 {"coin":"USDC","token":0,"total":"11256.53161","hold":"9821.917863","entryNtl":"0.0"},
                 {"coin":"+1230","total":"5.0","hold":"0.0","entryNtl":"2.1"}],
               "tokenToAvailableAfterMaintenance":[[0,"10522.568095"]]}"#,
        )
        .unwrap();
        let usdc = state.balances.iter().find(|b| b.coin == "USDC").unwrap();
        assert_eq!(scaled(&usdc.total), 1_125_653_161_000);
        assert_eq!(state.balances.len(), 2);
    }

    #[test]
    fn order_fill_and_funding_rows_decode() {
        let open: Vec<Order> = serde_json::from_str(
            r#"[{"coin":"BTC","isPositionTpsl":false,"isTrigger":false,"limitPx":"29792.0",
                 "oid":91490942,"orderType":"Limit","origSz":"5.0","reduceOnly":false,"side":"A",
                 "sz":"5.0","timestamp":1681247412573,"triggerCondition":"N/A","triggerPx":"0.0"},
                {"coin":"BTC","limitPx":"29792.0","oid":91490943,"side":"A","sz":"0.0",
                 "timestamp":1681247412573}]"#,
        )
        .unwrap();
        assert_eq!(open[0].order_type, "Limit");
        assert_eq!(open[1].oid, 91490943);

        let history: HistoricalOrder = serde_json::from_str(
            r#"{"order":{"coin":"ETH","side":"A","limitPx":"2412.7","sz":"0.0","oid":1,
                 "timestamp":1724361546645,"triggerCondition":"N/A","isTrigger":false,
                 "triggerPx":"0.0","children":[],"isPositionTpsl":false,"reduceOnly":true,
                 "orderType":"Market","origSz":"0.0076","tif":"FrontendMarket","cloid":null},
                "status":"filled","statusTimestamp":1724361546645}"#,
        )
        .unwrap();
        assert_eq!(order_status_code(&history.status), PC_ORD_FILLED);

        let fills: Vec<Fill> = serde_json::from_str(
            r#"[{"closedPnl":"0.0","coin":"AVAX","crossed":false,"dir":"Open Long",
                 "hash":"0xa166e3fa","oid":90542681,"px":"18.435","side":"B",
                 "startPosition":"26.86","sz":"93.53","time":1681222254710,"fee":"0.01",
                 "feeToken":"USDC","builderFee":"0.01","tid":118906512037719}]"#,
        )
        .unwrap();
        assert_eq!(fills[0].tid, 118906512037719);

        let funding: Vec<FundingEntry> = serde_json::from_str(
            r#"[{"delta":{"coin":"ETH","fundingRate":"0.0000417","szi":"49.1477",
                 "type":"funding","usdc":"-3.625312","nSamples":null},
                 "hash":"0xa166","time":1681222254710}]"#,
        )
        .unwrap();
        assert_eq!(funding[0].delta.n_samples, None);
    }

    #[test]
    fn order_statuses_map_by_family_including_ones_added_later() {
        for (status, code) in [
            ("open", PC_ORD_OPEN),
            ("filled", PC_ORD_FILLED),
            ("triggered", PC_ORD_TRIGGERED),
            ("marginCanceled", PC_ORD_MARGIN_CANCELED),
            ("canceled", PC_ORD_CANCELED),
            ("siblingFilledCanceled", PC_ORD_CANCELED),
            ("outcomeSettledCanceled", PC_ORD_CANCELED),
            ("scheduledCancel", PC_ORD_CANCELED),
            ("internalCancel", PC_ORD_CANCELED),
            ("tickRejected", PC_ORD_REJECTED),
            ("tooManyOpenOrdersRejected", PC_ORD_REJECTED),
            ("somethingNew", PC_ORD_UNKNOWN),
        ] {
            assert_eq!(order_status_code(status), code, "{status}");
        }
    }

    #[test]
    fn account_scoped_scalars_decode() {
        let data: ActiveAssetData = serde_json::from_str(
            r#"{"user":"0xb658","coin":"APT","leverage":{"type":"cross","value":3},
                 "maxTradeSzs":["24836370.44","24836370.44"],
                 "availableToTrade":["37019438.03","37019438.03"],"markPx":"4.4716"}"#,
        )
        .unwrap();
        assert_eq!(data.leverage.value, 3);

        let fees: UserFees =
            serde_json::from_str(r#"{"userCrossRate":"0.00045","userAddRate":"-0.00015"}"#).unwrap();
        assert_eq!(scaled(&fees.user_add_rate), -15_000);
    }

    #[test]
    fn rate_limit_remaining_counts_from_the_cap_not_the_surplus() {
        let limit = |used, cap, surplus| {
            serde_json::from_value::<UserRateLimit>(serde_json::json!({
                "cumVlm": "2854574.59", "nRequestsUsed": used, "nRequestsCap": cap,
                "nRequestsSurplus": surplus }))
            .unwrap()
            .remaining()
        };
        assert_eq!(limit(2890, 2_864_574, 0), 2_861_684);
        assert_eq!(limit(0, 10_000, 250), 10_250);
        assert_eq!(limit(10_400, 10_000, 0), -400);
    }
}
