/* parsec.h -- the C ABI between the Rust network layer and the C++ core.
   Layouts are pinned on both sides (tests/cpp/test_abi_layout.cpp, rust/src/ffi/types.rs);
   change a struct, a constant or a signature and PC_ABI_VERSION changes with it.
   Prices, sizes and USD amounts are int64 fixed point at 1e8. */
#ifndef PARSEC_H
#define PARSEC_H
#include <stdbool.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

#define PC_ABI_VERSION 4u
#define PC_COIN_LEN 16
#define PC_ERR_LEN 192
#define PC_MAX_LEVELS 24
#define PC_ASSET_NONE 0xFFFFFFFFu
#define PC_ADDR_STR_CAP 43 /* "0x" + 40 hex + NUL */

typedef struct pc_engine pc_engine;
typedef struct pc_setup pc_setup;
typedef uint64_t pc_req_id;
typedef int64_t pc_px;
typedef int64_t pc_qty;
typedef int64_t pc_usd;

typedef struct {
    uint32_t abi_version; /* PC_ABI_VERSION; a mismatch makes pc_engine_create return NULL */
    bool mainnet;
    char keystore_path[512]; /* empty, or a file that does not exist: no account connected */
    uint32_t event_queue_capacity;
    uint32_t io_worker_threads;
} pc_config;

/* pc_subscribe's `mask`. */
enum {
    PC_STREAM_BBO = 1u << 0,
    PC_STREAM_L2 = 1u << 1,
    PC_STREAM_TRADES = 1u << 2,
    PC_STREAM_ASSET_CTX = 1u << 3,
    PC_STREAM_CANDLE = 1u << 4,
};

/* pc_event::kind. */
enum {
    PC_EV_L2_BOOK = 1, PC_EV_BBO, PC_EV_TRADE, PC_EV_CANDLE, PC_EV_ASSET_CTX,
    PC_EV_ASSET_DATA, PC_EV_ORDER_UPDATE, PC_EV_FILL, PC_EV_POSITION, PC_EV_ACCOUNT,
    PC_EV_ORDER_ACK, PC_EV_CONN, PC_EV_RATE, PC_EV_ERROR, PC_EV_FUNDING, PC_EV_FEE_RATES,
    PC_EV_SPOT_BALANCE,
};

/* pc_event::flags. A snapshot replaces state instead of adding to it; one that spans several
   events is bracketed BEGIN..END and arrives contiguously, never interleaved with another. */
enum {
    PC_F_SNAPSHOT = 1u << 0,
    PC_F_SNAPSHOT_BEGIN = 1u << 1,
    PC_F_SNAPSHOT_END = 1u << 2,
    /* PC_EV_ORDER_UPDATE only: the order's past (`historicalOrders`), not what rests now.
       Without it a history backfill would repopulate the open-orders list. */
    PC_F_HISTORICAL = 1u << 3,
};

/* Candle intervals. The venue serves candles from 1m up; the sub-minute ones are folded
   locally from the trade stream and so have no history before the subscription. */
enum {
    PC_IV_1S = 0, PC_IV_5S, PC_IV_10S, PC_IV_30S,
    PC_IV_1M, PC_IV_5M, PC_IV_15M, PC_IV_30M, PC_IV_1H, PC_IV_4H, PC_IV_1D,
    PC_IV_COUNT,
};
#define PC_IV_FIRST_VENUE PC_IV_1M

/* pc_order_update::status. */
enum {
    PC_ORD_UNKNOWN = 0, PC_ORD_OPEN, PC_ORD_FILLED, PC_ORD_CANCELED,
    PC_ORD_TRIGGERED, PC_ORD_REJECTED, PC_ORD_MARGIN_CANCELED,
};

/* pc_order_ack::status. PC_ACK_ERR: the venue refused this order; `err` says why. */
enum {
    PC_ACK_RESTING = 0, PC_ACK_FILLED, PC_ACK_ERR, PC_ACK_WAITING_FOR_FILL,
    PC_ACK_WAITING_FOR_TRIGGER, PC_ACK_SUCCESS,
};

enum { PC_SOCK_MARKET = 0, PC_SOCK_USER };
enum { PC_CONN_DISCONNECTED = 0, PC_CONN_CONNECTED, PC_CONN_RECONNECTING };

/* pc_fetch's `what`: a one-shot REST pull whose result arrives as events with its req_id.
   Everything after PC_FETCH_META except the candle snapshot needs an unlocked account. */
enum {
    PC_FETCH_META = 1, PC_FETCH_CLEARINGHOUSE_STATE, PC_FETCH_OPEN_ORDERS,
    PC_FETCH_USER_FILLS, PC_FETCH_USER_FUNDING, PC_FETCH_HISTORICAL_ORDERS,
    PC_FETCH_CANDLE_SNAPSHOT, PC_FETCH_ACTIVE_ASSET_DATA, PC_FETCH_USER_RATE_LIMIT,
    PC_FETCH_USER_FEES, PC_FETCH_SPOT_STATE,
};

/* pc_fill::dir: what the fill did to the position, which the side alone cannot say. */
enum {
    PC_DIR_UNKNOWN = 0, PC_DIR_OPEN_LONG, PC_DIR_CLOSE_LONG, PC_DIR_OPEN_SHORT,
    PC_DIR_CLOSE_SHORT, PC_DIR_LONG_TO_SHORT, PC_DIR_SHORT_TO_LONG, PC_DIR_LIQUIDATION,
    PC_DIR_BUY, PC_DIR_SELL,
};

enum { PC_TIF_GTC = 0, PC_TIF_IOC, PC_TIF_ALO };
enum { PC_TPSL_NONE = 0, PC_TPSL_TP, PC_TPSL_SL };
enum { PC_GROUP_NA = 0, PC_GROUP_NORMAL_TPSL, PC_GROUP_POSITION_TPSL };

typedef struct { pc_px px; pc_qty sz; } pc_level;

/* The whole book, best level first on each side, after every change. */
typedef struct {
    uint8_t n_bid, n_ask;
    pc_level bids[PC_MAX_LEVELS], asks[PC_MAX_LEVELS];
} pc_l2;

typedef struct { pc_level bid, ask; bool has_bid, has_ask; } pc_bbo;
typedef struct { pc_px px; pc_qty sz; uint64_t tid, time_ms; uint8_t is_buy; } pc_trade;
typedef struct {
    uint64_t open_ms, close_ms;
    pc_px o, h, l, c; pc_qty v;
    uint32_t n; uint8_t interval;
} pc_candle;
typedef struct {
    pc_px mark, oracle, mid, prev_day;
    pc_usd day_ntl_vlm, open_interest;
    int64_t funding_1e8;
} pc_asset_ctx;

/* `max_trade_*` are base quantities, `avail_*` USDC notionals, per side. */
typedef struct {
    pc_qty max_trade_buy, max_trade_sell;
    pc_usd avail_buy, avail_sell;
    pc_px mark; uint32_t leverage; uint8_t is_cross;
} pc_asset_data;

/* Effective fee rates as 1e8 fractions (0.045% is 45000); maker is negative for a rebate. */
typedef struct { int64_t maker_rate, taker_rate; } pc_fee_rates;

/* For a trigger order `trigger_px` is where it rests and `px` the limit it becomes on firing
   (far from the market for a market trigger). The live order stream carries no trigger
   fields; they come with the open-orders snapshot. */
typedef struct {
    uint64_t oid; uint16_t status;
    pc_px px; pc_qty sz, orig_sz; pc_px trigger_px;
    uint8_t is_buy, reduce_only, is_trigger, tpsl, is_market_trigger;
} pc_order_update;

/* `fee` already includes any builder fee. */
typedef struct {
    uint64_t oid, tid;
    pc_px px; pc_qty qty; pc_usd fee, closed_pnl;
    uint8_t is_buy, is_taker, dir;
} pc_fill;

typedef struct {
    pc_qty szi; pc_px entry_px, liq_px;
    pc_usd position_value, unrealized_pnl, margin_used, cum_funding;
    int32_t roe_bps; uint32_t leverage; uint8_t is_cross;
} pc_position;

/* `account_value`, `total_margin_used` and `total_ntl_pos` cover cross and isolated together.
   `cross_account_value` and `cross_maintenance_margin` are the cross-only pair a liquidation
   estimate needs: isolated equity cannot be pulled in to defend a cross position. */
typedef struct {
    pc_usd account_value, cross_account_value, total_margin_used, total_ntl_pos, withdrawable,
        cross_maintenance_margin;
} pc_account;

/* The account's USDC spot row. `total` is all USDC the account holds, INCLUDING what is
   deployed as perp equity -- it contains pc_account::account_value, it is not beside it. */
typedef struct { pc_usd total, hold; } pc_spot;

typedef struct {
    uint16_t status; uint64_t oid;
    pc_qty filled_sz; pc_px avg_px;
    char err[PC_ERR_LEN];
} pc_order_ack;

/* `rtt_us`: last ping/pong round trip in microseconds, 0 until measured. */
typedef struct { uint8_t socket, state; uint32_t reconnects, rtt_us; } pc_conn;

/* The address's remaining action budget, or `remaining` < 0 when the venue answered 429 and
   `reset_ms` is how long it asked the client to wait. */
typedef struct { int64_t remaining; uint64_t reset_ms; } pc_rate;

/* `code` < 0 is a failure, 0 informational, > 0 a warning. Always NUL-terminated. */
typedef struct { int32_t code; char msg[PC_ERR_LEN]; } pc_error;

/* A funding payment: `usdc` is negative when paid, positive when received. */
typedef struct { pc_usd usdc; pc_qty szi; int64_t rate_1e8; uint32_t n_samples; } pc_funding;

typedef struct {
    uint16_t kind, flags;
    uint32_t asset; /* index into the perp universe, or PC_ASSET_NONE */
    pc_req_id req_id;
    uint64_t exch_time_ms, recv_time_ns;
    union {
        pc_l2 l2; pc_bbo bbo; pc_trade trade; pc_candle candle; pc_asset_ctx asset_ctx;
        pc_asset_data asset_data; pc_fee_rates fee_rates; pc_order_update order_update;
        pc_fill fill; pc_position position; pc_account account; pc_spot spot;
        pc_order_ack ack; pc_conn conn; pc_rate rate; pc_error error; pc_funding funding;
    } u;
} pc_event;

/* `tpsl` != PC_TPSL_NONE makes it a trigger order resting at `trigger_px`; an all-zero
   `cloid` means none. */
typedef struct {
    uint32_t asset; uint8_t is_buy, reduce_only, tif, tpsl;
    pc_px limit_px; pc_qty sz; pc_px trigger_px;
    uint8_t is_market_trigger;
    uint8_t cloid[16];
} pc_order;
typedef struct { uint8_t grouping, n_orders; pc_order orders[4]; } pc_order_req;

/* --- engine ------------------------------------------------------------------------- */
uint32_t pc_abi_version(void);
pc_engine* pc_engine_create(const pc_config* cfg);
void pc_engine_destroy(pc_engine*);
/* Why the last int32-returning call on this engine failed, or why the last unlock did. */
int32_t pc_last_error(pc_engine*, char* out, uint32_t cap);
/* Copies up to `max` events, waiting up to `timeout_ns` for the first. Account, order and
   error events are never dropped; live market data drops its oldest tick under overload. */
int32_t pc_poll(pc_engine*, pc_event* out, uint32_t max, uint64_t timeout_ns);

/* --- market data ---------------------------------------------------------------------- */
/* `interval` applies to PC_STREAM_CANDLE. `n_sig_figs` / `mantissa` apply to PC_STREAM_L2 and
   ask the venue to aggregate the book (`n_sig_figs` <= 0 and `mantissa` 0: its native tick).
   An unsubscribe must repeat the arguments of the subscribe it undoes. Subscriptions survive
   reconnects. */
int32_t pc_subscribe(pc_engine*, const char* coin, uint32_t mask, uint8_t interval,
                     int8_t n_sig_figs, uint8_t mantissa);
int32_t pc_unsubscribe(pc_engine*, const char* coin, uint32_t mask, uint8_t interval,
                       int8_t n_sig_figs, uint8_t mantissa);
/* `coin` and `interval` are used by the fetches that need them, ignored otherwise. */
pc_req_id pc_fetch(pc_engine*, uint32_t what, const char* coin, uint8_t interval);
int32_t pc_asset_count(pc_engine*);
/* `only_isolated`: the market cannot use cross margin. `is_delisted`: still resolvable, so
   old fills and positions keep their names, but no longer tradable. */
int32_t pc_asset_info(pc_engine*, uint32_t asset, char* name_out, uint32_t cap,
                      uint8_t* sz_decimals, uint32_t* max_leverage, uint8_t* only_isolated,
                      uint8_t* is_delisted);

/* --- trading: each returns a request id (0 if the arguments were unusable); the outcome
       arrives as PC_EV_ORDER_ACK or PC_EV_ERROR events carrying that id ----------------- */
pc_req_id pc_place_order(pc_engine*, const pc_order_req*);
pc_req_id pc_cancel_order(pc_engine*, uint32_t asset, uint64_t oid);
/* Cancels every resting order on the perp markets parsec trades. */
pc_req_id pc_cancel_all(pc_engine*);
pc_req_id pc_set_leverage(pc_engine*, uint32_t asset, bool is_cross, uint32_t leverage);

/* --- account: unlock a stored agent key ------------------------------------------------ */
enum {
    PC_AUTH_NO_KEYSTORE = 0, /* nothing connected: run the pc_setup flow */
    PC_AUTH_LOCKED,
    PC_AUTH_UNLOCKING,
    PC_AUTH_UNLOCKED,
    PC_AUTH_FAILED,  /* wrong passphrase or unreadable keystore; may be retried */
    PC_AUTH_EXPIRED, /* the agent approval lapsed; no passphrase can help */
};
int32_t pc_auth_status(pc_engine*);
/* Starts an unlock and returns at once; poll pc_auth_status (a failure's reason also arrives
   as a PC_EV_ERROR). `passphrase` is a WRITABLE buffer and is zeroed before return. */
int32_t pc_unlock(pc_engine*, char* passphrase);
/* Adopts a keystore written after startup. Refused once unlocking or unlocked. */
int32_t pc_set_keystore_path(pc_engine*, const char* path);
/* Deletes the local keystores of both networks; returns how many, or -1 (unlocked, or a
   delete failed). Local only: the agent stays approved at the venue until it expires. */
int32_t pc_reset_accounts(pc_engine*);
/* Reads a keystore's cleartext header, so a prompt can name the account before unlocking. */
int32_t pc_keystore_peek(const char* path, char* master_out, uint32_t master_cap,
                         uint64_t* valid_until_ms, bool* is_mainnet);

/* --- account: connect one. parsec never stores the account's own key: it creates an agent
       wallet, has the account approve it once, and stores only the agent key, encrypted.
       The agent can trade but cannot withdraw. Every call blocks; use a worker thread. --- */
pc_setup* pc_setup_begin(bool mainnet);
void pc_setup_free(pc_setup*);
int32_t pc_setup_last_error(pc_setup*, char* out, uint32_t cap);
/* Signs the approval. `master_sk_hex` is a WRITABLE buffer, zeroed before return on every
   path; the key is used for this one signature and is never stored or sent. */
int32_t pc_setup_sign_with_master(pc_setup*, char* master_sk_hex);
/* Posts the approval; 0 only if the venue accepted it. */
int32_t pc_setup_submit(pc_setup*);
/* Encrypts the agent key (seconds of Argon2id) into `path`, mode 0600. Refuses before
   approval, with an empty passphrase, or over an existing file. */
int32_t pc_setup_write_keystore(pc_setup*, const char* passphrase, const char* path);

#ifdef __cplusplus
}
#endif
#endif
