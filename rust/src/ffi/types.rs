//! `#[repr(C)]` mirror of include/parsec/parsec.h. Layouts are pinned by `abi_layout` below and
//! by tests/cpp/test_abi_layout.cpp; change both sides, and `PC_ABI_VERSION`, together.
use std::os::raw::c_char;

pub const PC_ABI_VERSION: u32 = 4;
pub const PC_MAX_LEVELS: usize = 24;
pub const PC_ERR_LEN: usize = 192;
pub const PC_ASSET_NONE: u32 = u32::MAX;

pub const PC_STREAM_BBO: u32 = 1 << 0;
pub const PC_STREAM_L2: u32 = 1 << 1;
pub const PC_STREAM_TRADES: u32 = 1 << 2;
pub const PC_STREAM_ASSET_CTX: u32 = 1 << 3;
pub const PC_STREAM_CANDLE: u32 = 1 << 4;

pub const PC_EV_L2_BOOK: u16 = 1;
pub const PC_EV_BBO: u16 = 2;
pub const PC_EV_TRADE: u16 = 3;
pub const PC_EV_CANDLE: u16 = 4;
pub const PC_EV_ASSET_CTX: u16 = 5;
pub const PC_EV_ASSET_DATA: u16 = 6;
pub const PC_EV_ORDER_UPDATE: u16 = 7;
pub const PC_EV_FILL: u16 = 8;
pub const PC_EV_POSITION: u16 = 9;
pub const PC_EV_ACCOUNT: u16 = 10;
pub const PC_EV_ORDER_ACK: u16 = 11;
pub const PC_EV_CONN: u16 = 12;
pub const PC_EV_RATE: u16 = 13;
pub const PC_EV_ERROR: u16 = 14;
pub const PC_EV_FUNDING: u16 = 15;
pub const PC_EV_FEE_RATES: u16 = 16;
pub const PC_EV_SPOT_BALANCE: u16 = 17;

pub const PC_F_SNAPSHOT: u16 = 1 << 0;
pub const PC_F_SNAPSHOT_BEGIN: u16 = 1 << 1;
pub const PC_F_SNAPSHOT_END: u16 = 1 << 2;
/// `PC_EV_ORDER_UPDATE` only: the order's past (`historicalOrders`), not what rests now.
pub const PC_F_HISTORICAL: u16 = 1 << 3;

pub const PC_ORD_UNKNOWN: u16 = 0;
pub const PC_ORD_OPEN: u16 = 1;
pub const PC_ORD_FILLED: u16 = 2;
pub const PC_ORD_CANCELED: u16 = 3;
pub const PC_ORD_TRIGGERED: u16 = 4;
pub const PC_ORD_REJECTED: u16 = 5;
pub const PC_ORD_MARGIN_CANCELED: u16 = 6;

pub const PC_FETCH_META: u32 = 1;
pub const PC_FETCH_CLEARINGHOUSE_STATE: u32 = 2;
pub const PC_FETCH_OPEN_ORDERS: u32 = 3;
pub const PC_FETCH_USER_FILLS: u32 = 4;
pub const PC_FETCH_USER_FUNDING: u32 = 5;
pub const PC_FETCH_HISTORICAL_ORDERS: u32 = 6;
pub const PC_FETCH_CANDLE_SNAPSHOT: u32 = 7;
pub const PC_FETCH_ACTIVE_ASSET_DATA: u32 = 8;
pub const PC_FETCH_USER_RATE_LIMIT: u32 = 9;
pub const PC_FETCH_USER_FEES: u32 = 10;
pub const PC_FETCH_SPOT_STATE: u32 = 11;

pub const PC_ACK_RESTING: u16 = 0;
pub const PC_ACK_FILLED: u16 = 1;
pub const PC_ACK_ERR: u16 = 2;
pub const PC_ACK_WAITING_FOR_FILL: u16 = 3;
pub const PC_ACK_WAITING_FOR_TRIGGER: u16 = 4;
pub const PC_ACK_SUCCESS: u16 = 5;

pub const PC_SOCK_MARKET: u8 = 0;
pub const PC_SOCK_USER: u8 = 1;
pub const PC_CONN_DISCONNECTED: u8 = 0;
pub const PC_CONN_CONNECTED: u8 = 1;
pub const PC_CONN_RECONNECTING: u8 = 2;

pub const PC_TIF_GTC: u8 = 0;
pub const PC_TIF_IOC: u8 = 1;
pub const PC_TIF_ALO: u8 = 2;

pub const PC_DIR_UNKNOWN: u8 = 0;
pub const PC_DIR_OPEN_LONG: u8 = 1;
pub const PC_DIR_CLOSE_LONG: u8 = 2;
pub const PC_DIR_OPEN_SHORT: u8 = 3;
pub const PC_DIR_CLOSE_SHORT: u8 = 4;
pub const PC_DIR_LONG_TO_SHORT: u8 = 5;
pub const PC_DIR_SHORT_TO_LONG: u8 = 6;
pub const PC_DIR_LIQUIDATION: u8 = 7;
pub const PC_DIR_BUY: u8 = 8;
pub const PC_DIR_SELL: u8 = 9;

pub const PC_TPSL_NONE: u8 = 0;
pub const PC_TPSL_TP: u8 = 1;
pub const PC_TPSL_SL: u8 = 2;

pub const PC_GROUP_NORMAL_TPSL: u8 = 1;
pub const PC_GROUP_POSITION_TPSL: u8 = 2;

pub const PC_AUTH_NO_KEYSTORE: u8 = 0;
pub const PC_AUTH_LOCKED: u8 = 1;
pub const PC_AUTH_UNLOCKING: u8 = 2;
pub const PC_AUTH_UNLOCKED: u8 = 3;
pub const PC_AUTH_FAILED: u8 = 4;
pub const PC_AUTH_EXPIRED: u8 = 5;

/// Candle intervals the venue serves, as (PC_IV_* id, wire name, bucket width in ms). Ids
/// 0..=3 are the sub-minute series the C++ side folds from trades; they have no wire name.
pub const VENUE_INTERVALS: [(u8, &str, u64); 7] = [
    (4, "1m", 60_000),
    (5, "5m", 5 * 60_000),
    (6, "15m", 15 * 60_000),
    (7, "30m", 30 * 60_000),
    (8, "1h", 60 * 60_000),
    (9, "4h", 4 * 60 * 60_000),
    (10, "1d", 24 * 60 * 60_000),
];
pub const PC_IV_1M: u8 = 4;

#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcConfig {
    pub abi_version: u32,
    pub mainnet: bool,
    pub keystore_path: [c_char; 512],
    pub event_queue_capacity: u32,
    pub io_worker_threads: u32,
}
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct PcLevel {
    pub px: i64,
    pub sz: i64,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcL2 {
    pub n_bid: u8,
    pub n_ask: u8,
    pub bids: [PcLevel; PC_MAX_LEVELS],
    pub asks: [PcLevel; PC_MAX_LEVELS],
}
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct PcBbo {
    pub bid: PcLevel,
    pub ask: PcLevel,
    pub has_bid: bool,
    pub has_ask: bool,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcTrade {
    pub px: i64,
    pub sz: i64,
    pub tid: u64,
    pub time_ms: u64,
    pub is_buy: u8,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcCandle {
    pub open_ms: u64,
    pub close_ms: u64,
    pub o: i64,
    pub h: i64,
    pub l: i64,
    pub c: i64,
    pub v: i64,
    pub n: u32,
    pub interval: u8,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcAssetCtx {
    pub mark: i64,
    pub oracle: i64,
    pub mid: i64,
    pub prev_day: i64,
    pub day_ntl_vlm: i64,
    pub open_interest: i64,
    pub funding_1e8: i64,
}
/// `max_trade_*` are base quantities, `avail_*` USDC notionals (`activeAssetData`).
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcAssetData {
    pub max_trade_buy: i64,
    pub max_trade_sell: i64,
    pub avail_buy: i64,
    pub avail_sell: i64,
    pub mark: i64,
    pub leverage: u32,
    pub is_cross: u8,
}
/// Effective `userFees` rates at 1e8; the maker rate is negative for a rebate.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcFeeRates {
    pub maker_rate: i64,
    pub taker_rate: i64,
}
/// `trigger_px` is where a trigger order rests; `px` is the limit it becomes once it fires.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcOrderUpdate {
    pub oid: u64,
    pub status: u16,
    pub px: i64,
    pub sz: i64,
    pub orig_sz: i64,
    pub trigger_px: i64,
    pub is_buy: u8,
    pub reduce_only: u8,
    pub is_trigger: u8,
    pub tpsl: u8,
    pub is_market_trigger: u8,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcFill {
    pub oid: u64,
    pub tid: u64,
    pub px: i64,
    pub qty: i64,
    pub fee: i64,
    pub closed_pnl: i64,
    pub is_buy: u8,
    pub is_taker: u8,
    pub dir: u8,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcPosition {
    pub szi: i64,
    pub entry_px: i64,
    pub liq_px: i64,
    pub position_value: i64,
    pub unrealized_pnl: i64,
    pub margin_used: i64,
    pub cum_funding: i64,
    pub roe_bps: i32,
    pub leverage: u32,
    pub is_cross: u8,
}
/// `account_value` is cross + isolated (`marginSummary`); `cross_account_value` and
/// `cross_maintenance_margin` are the cross-only pair a liquidation estimate needs.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcAccount {
    pub account_value: i64,
    pub cross_account_value: i64,
    pub total_margin_used: i64,
    pub total_ntl_pos: i64,
    pub withdrawable: i64,
    pub cross_maintenance_margin: i64,
}
/// The USDC row of `spotClearinghouseState`.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcSpot {
    pub total: i64,
    pub hold: i64,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcOrderAck {
    pub status: u16,
    pub oid: u64,
    pub filled_sz: i64,
    pub avg_px: i64,
    pub err: [c_char; PC_ERR_LEN],
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcConn {
    pub socket: u8,
    pub state: u8,
    pub reconnects: u32,
    /// Last ping/pong round trip in microseconds; 0 until measured.
    pub rtt_us: u32,
}
/// Address-based action budget from `userRateLimit`; `remaining` < 0 means unknown.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcRate {
    pub remaining: i64,
    pub reset_ms: u64,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcError {
    pub code: i32,
    pub msg: [c_char; PC_ERR_LEN],
}
/// A funding payment; `usdc` is negative when paid, positive when received.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcFunding {
    pub usdc: i64,
    pub szi: i64,
    pub rate_1e8: i64,
    pub n_samples: u32,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub union PcEventUnion {
    pub l2: PcL2,
    pub bbo: PcBbo,
    pub trade: PcTrade,
    pub candle: PcCandle,
    pub asset_ctx: PcAssetCtx,
    pub asset_data: PcAssetData,
    pub fee_rates: PcFeeRates,
    pub order_update: PcOrderUpdate,
    pub fill: PcFill,
    pub position: PcPosition,
    pub account: PcAccount,
    pub spot: PcSpot,
    pub ack: PcOrderAck,
    pub conn: PcConn,
    pub rate: PcRate,
    pub error: PcError,
    pub funding: PcFunding,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcEvent {
    pub kind: u16,
    pub flags: u16,
    pub asset: u32,
    pub req_id: u64,
    pub exch_time_ms: u64,
    pub recv_time_ns: u64,
    pub u: PcEventUnion,
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcOrder {
    pub asset: u32,
    pub is_buy: u8,
    pub reduce_only: u8,
    pub tif: u8,
    pub tpsl: u8,
    pub limit_px: i64,
    pub sz: i64,
    pub trigger_px: i64,
    pub is_market_trigger: u8,
    pub cloid: [u8; 16],
}
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PcOrderReq {
    pub grouping: u8,
    pub n_orders: u8,
    pub orders: [PcOrder; 4],
}

/// The longest prefix of `text` that fits in `max` bytes without splitting a character.
pub fn truncated(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `text` as a fixed C buffer: truncated to fit, and always NUL-terminated.
pub fn c_text<const N: usize>(text: &str) -> [c_char; N] {
    let mut out = [0; N];
    for (dst, src) in out.iter_mut().zip(truncated(text, N - 1).bytes()) {
        *dst = src as c_char;
    }
    out
}

/// Flags for element `i` of an `n`-element snapshot run.
pub fn run_flags(i: usize, n: usize) -> u16 {
    let mut flags = PC_F_SNAPSHOT;
    if i == 0 {
        flags |= PC_F_SNAPSHOT_BEGIN;
    }
    if i + 1 == n {
        flags |= PC_F_SNAPSHOT_END;
    }
    flags
}

impl PcEvent {
    pub fn new(kind: u16, asset: u32, exch_time_ms: u64, req_id: u64, u: PcEventUnion) -> Self {
        Self {
            kind,
            flags: 0,
            asset,
            req_id,
            exch_time_ms,
            recv_time_ns: crate::ffi::monotonic_ns(),
            u,
        }
    }

    pub fn flagged(mut self, flags: u16) -> Self {
        self.flags = flags;
        self
    }

    /// `code` 0 is informational; negative codes are failures the UI surfaces.
    pub fn error(code: i32, message: &str, req_id: u64) -> Self {
        let error = PcError {
            code,
            msg: c_text(message),
        };
        Self::new(PC_EV_ERROR, PC_ASSET_NONE, 0, req_id, PcEventUnion { error })
    }

    pub fn rate(remaining: i64, reset_ms: u64, req_id: u64) -> Self {
        let rate = PcRate {
            remaining,
            reset_ms,
        };
        Self::new(PC_EV_RATE, PC_ASSET_NONE, 0, req_id, PcEventUnion { rate })
    }

    pub fn conn(socket: u8, state: u8, reconnects: u32, rtt_us: u32) -> Self {
        let conn = PcConn {
            socket,
            state,
            reconnects,
            rtt_us,
        };
        Self::new(PC_EV_CONN, PC_ASSET_NONE, 0, 0, PcEventUnion { conn })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn abi_layout() {
        assert_eq!(size_of::<PcLevel>(), 16);
        assert_eq!(size_of::<PcL2>(), 776);
        assert_eq!(size_of::<PcBbo>(), 40);
        assert_eq!(size_of::<PcOrderUpdate>(), 56);
        assert_eq!(size_of::<PcFill>(), 56);
        assert_eq!(size_of::<PcOrderAck>(), 224);
        assert_eq!(size_of::<PcError>(), 196);
        assert_eq!(size_of::<PcEvent>(), 808);
        assert_eq!(offset_of!(PcEvent, u), 32);
        assert_eq!(align_of::<PcEvent>(), 8);
        assert_eq!(size_of::<PcOrder>(), 56);
        assert_eq!(size_of::<PcOrderReq>(), 232);
        assert_eq!(size_of::<PcConfig>(), 528);
    }

    #[test]
    fn c_text_always_terminates_and_never_splits_a_character() {
        let long = "é".repeat(200);
        let buf: [c_char; PC_ERR_LEN] = c_text(&long);
        assert_eq!(buf[PC_ERR_LEN - 1], 0);
        let bytes: Vec<u8> = buf.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        assert!(std::str::from_utf8(&bytes).is_ok());
        assert_eq!(bytes.len(), 190);
    }
}
