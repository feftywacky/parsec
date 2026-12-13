//! The C ABI declared in include/parsec/parsec.h. Every entry point follows three rules: a
//! panic never unwinds into C++ (`guard` turns it into the failure value), null arguments
//! are refused rather than dereferenced, and a secret passed in is wiped before returning.
pub mod actions;
pub mod fetch;
pub mod queue;
pub mod setup;
pub mod types;

use crate::session::Session;
use crate::signer::keystore::Keystore;
use crate::transport::http::{install_tls_provider, HttpClient};
use crate::transport::user_ws;
use crate::transport::ws::{self, Command, Subscription};
use crate::universe::SharedRegistry;
use fetch::Ctx;
use queue::EventQueue;
use std::ffi::{c_char, CStr};
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use types::*;
use zeroize::Zeroizing;

/// Nanoseconds on the process-wide monotonic clock that stamps `recv_time_ns`.
pub(crate) fn monotonic_ns() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub struct PcEngine {
    runtime: tokio::runtime::Runtime,
    commands: mpsc::UnboundedSender<Command>,
    ctx: Ctx,
    next_request: AtomicU64,
    last_error: Arc<Mutex<String>>,
    session: Arc<RwLock<Option<Arc<Session>>>>,
    auth_status: Arc<AtomicU8>,
    mainnet: bool,
    keystore_path: Mutex<Option<String>>,
    /// Expiry of the configured keystore, 0 if unknown. Cached because `pc_auth_status` is
    /// polled every frame and must not touch the disk.
    keystore_valid_until: AtomicU64,
}

impl PcEngine {
    fn request(&self) -> u64 {
        self.next_request.fetch_add(1, Ordering::Relaxed)
    }

    fn session(&self) -> Option<Arc<Session>> {
        self.session.read().ok()?.clone()
    }

    /// True once an unlock is running or done; the keystore is pinned from then on.
    fn is_signed_in(&self) -> bool {
        matches!(self.auth_status.load(Ordering::Acquire), PC_AUTH_UNLOCKING | PC_AUTH_UNLOCKED)
    }

    fn fail(&self, message: impl Into<String>) -> i32 {
        *lock(&self.last_error) = message.into();
        -1
    }

    fn set_keystore(&self, path: Option<String>) {
        let valid_until = path.as_deref().and_then(Keystore::read).map_or(0, |k| k.valid_until_ms);
        self.keystore_valid_until.store(valid_until, Ordering::Relaxed);
        *lock(&self.keystore_path) = path;
        self.auth_status.store(PC_AUTH_LOCKED, Ordering::Release);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs an FFI body, mapping a panic to `fallback`.
pub(crate) fn guard<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// Borrows a caller's NUL-terminated UTF-8 string; `None` if it is null or not UTF-8.
pub(crate) unsafe fn c_str<'a>(text: *const c_char) -> Option<&'a str> {
    if text.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}

/// Copies `value` into a caller buffer with its NUL and returns the length, or -1 when it
/// does not fit: an address or a path must never be silently cut short.
pub(crate) unsafe fn write_c_string(value: &str, out: *mut c_char, cap: u32) -> i32 {
    if out.is_null() || value.len() >= cap as usize {
        return -1;
    }
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr().cast(), out, value.len());
        *out.add(value.len()) = 0;
    }
    value.len() as i32
}

/// Zeroes a caller's NUL-terminated secret in place. The writes are volatile so they cannot
/// be optimised away as dead stores.
pub(crate) unsafe fn wipe(secret: *mut c_char) {
    let mut cursor = secret;
    while !cursor.is_null() && unsafe { ptr::read_volatile(cursor) } != 0 {
        unsafe {
            ptr::write_volatile(cursor, 0);
            cursor = cursor.add(1);
        }
    }
}

#[no_mangle]
pub extern "C" fn pc_abi_version() -> u32 {
    PC_ABI_VERSION
}

/// # Safety
/// `cfg` is null or points to a valid `pc_config`.
#[no_mangle]
pub unsafe extern "C" fn pc_engine_create(cfg: *const PcConfig) -> *mut PcEngine {
    guard(ptr::null_mut(), || {
        let Some(config) = (unsafe { cfg.as_ref() }).filter(|c| c.abi_version == PC_ABI_VERSION)
        else {
            return ptr::null_mut();
        };
        install_tls_provider();
        let build = || -> Option<PcEngine> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(config.io_worker_threads.clamp(1, 4) as usize)
                .enable_all()
                .build()
                .ok()?;
            let ctx = Ctx {
                http: HttpClient::new(config.mainnet).ok()?,
                events: EventQueue::new(config.event_queue_capacity as usize),
                registry: SharedRegistry::default(),
            };
            let (commands, receiver) = mpsc::unbounded_channel();
            runtime.spawn(ws::run(receiver, ctx.events.clone(), config.mainnet, ctx.registry.clone()));
            let path: Vec<u8> =
                config.keystore_path.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
            let engine = PcEngine {
                runtime,
                commands,
                ctx,
                next_request: AtomicU64::new(1),
                last_error: Arc::default(),
                session: Arc::new(RwLock::new(None)),
                auth_status: Arc::new(AtomicU8::new(PC_AUTH_LOCKED)),
                mainnet: config.mainnet,
                keystore_path: Mutex::new(None),
                keystore_valid_until: AtomicU64::new(0),
            };
            // A path with no file behind it means "not connected yet", not "locked".
            engine.set_keystore(String::from_utf8(path).ok().filter(|p| Path::new(p).is_file()));
            Some(engine)
        };
        build().map_or(ptr::null_mut(), |engine| Box::into_raw(Box::new(engine)))
    })
}

/// # Safety
/// `engine` is null or came from `pc_engine_create` and is not used again.
#[no_mangle]
pub unsafe extern "C" fn pc_engine_destroy(engine: *mut PcEngine) {
    if !engine.is_null() {
        guard((), || drop(unsafe { Box::from_raw(engine) }));
    }
}

/// # Safety
/// `engine` is null or live; `out` is null or has room for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn pc_last_error(engine: *mut PcEngine, out: *mut c_char, cap: u32) -> i32 {
    guard(-1, || {
        let Some(engine) = (unsafe { engine.as_ref() }) else { return -1 };
        let message = lock(&engine.last_error).clone();
        unsafe { write_c_string(truncated(&message, (cap as usize).saturating_sub(1)), out, cap) }
    })
}

/// # Safety
/// `engine` is null or live; `out` is null or has room for `max` events.
#[no_mangle]
pub unsafe extern "C" fn pc_poll(engine: *mut PcEngine, out: *mut PcEvent, max: u32, timeout_ns: u64) -> i32 {
    guard(-1, || {
        let Some(engine) = (unsafe { engine.as_ref() }).filter(|_| !out.is_null() && max > 0) else {
            return -1;
        };
        let events = &engine.ctx.events;
        let mut next = events.pop();
        if next.is_none() && timeout_ns > 0 {
            events.wait(Duration::from_nanos(timeout_ns));
            next = events.pop();
        }
        let mut n = 0;
        while let Some(event) = next {
            unsafe { out.add(n).write(event) };
            n += 1;
            // Stop before popping an event there is no room to hand over.
            next = if n < max as usize { events.pop() } else { None };
        }
        n as i32
    })
}

unsafe fn subscription(
    engine: *mut PcEngine,
    coin: *const c_char,
    mask: u32,
    interval: u8,
    n_sig_figs: i8,
    mantissa: u8,
    subscribe: bool,
) -> i32 {
    guard(-1, || {
        let (Some(engine), Some(coin)) = (unsafe { engine.as_ref() }, unsafe { c_str(coin) }) else {
            return -1;
        };
        let sub = Subscription {
            coin: coin.to_owned(),
            mask,
            interval,
            n_sig_figs: (n_sig_figs > 0).then_some(n_sig_figs as u8),
            mantissa: (mantissa != 0).then_some(mantissa),
        };
        let command = if subscribe { Command::Subscribe(sub) } else { Command::Unsubscribe(sub) };
        if engine.commands.send(command).is_ok() { 0 } else { -1 }
    })
}

/// # Safety
/// `engine` is null or live; `coin` is null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pc_subscribe(
    engine: *mut PcEngine,
    coin: *const c_char,
    mask: u32,
    interval: u8,
    n_sig_figs: i8,
    mantissa: u8,
) -> i32 {
    unsafe { subscription(engine, coin, mask, interval, n_sig_figs, mantissa, true) }
}

/// # Safety
/// As `pc_subscribe`.
#[no_mangle]
pub unsafe extern "C" fn pc_unsubscribe(
    engine: *mut PcEngine,
    coin: *const c_char,
    mask: u32,
    interval: u8,
    n_sig_figs: i8,
    mantissa: u8,
) -> i32 {
    unsafe { subscription(engine, coin, mask, interval, n_sig_figs, mantissa, false) }
}

/// # Safety
/// `engine` is null or live; `coin` is null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pc_fetch(engine: *mut PcEngine, what: u32, coin: *const c_char, interval: u8) -> u64 {
    guard(0, || {
        let Some(engine) = (unsafe { engine.as_ref() }) else { return 0 };
        let id = engine.request();
        let coin = unsafe { c_str(coin) }.map(str::to_owned);
        let master = engine.session().map(|session| session.master_address());
        engine.runtime.spawn(fetch::dispatch(what, coin, interval, id, engine.ctx.clone(), master));
        id
    })
}

/// Starts a signed action on the unlocked session and returns its request id. With nothing
/// unlocked the request still gets an id and fails through the event queue (code -2), so
/// callers have one failure path.
unsafe fn authed<F, Fut>(engine: *mut PcEngine, action: F) -> u64
where
    F: FnOnce(Arc<Session>, Ctx, u64) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    guard(0, || {
        let Some(engine) = (unsafe { engine.as_ref() }) else { return 0 };
        let id = engine.request();
        match engine.session() {
            Some(session) => drop(engine.runtime.spawn(action(session, engine.ctx.clone(), id))),
            None => engine.ctx.events.push(PcEvent::error(
                -2,
                "connect and unlock an account before trading",
                id,
            )),
        }
        id
    })
}

/// # Safety
/// `engine` is null or live; `req` is null or points to a valid `pc_order_req`.
#[no_mangle]
pub unsafe extern "C" fn pc_place_order(engine: *mut PcEngine, req: *const PcOrderReq) -> u64 {
    let Some(req) = (unsafe { req.as_ref() }).copied() else { return 0 };
    unsafe { authed(engine, move |session, ctx, id| actions::place_order(session, ctx, id, req)) }
}

/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_cancel_order(engine: *mut PcEngine, asset: u32, oid: u64) -> u64 {
    unsafe { authed(engine, move |session, ctx, id| actions::cancel_order(session, ctx, id, asset, oid)) }
}

/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_cancel_all(engine: *mut PcEngine) -> u64 {
    unsafe { authed(engine, actions::cancel_all) }
}

/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_set_leverage(engine: *mut PcEngine, asset: u32, is_cross: bool, leverage: u32) -> u64 {
    unsafe {
        authed(engine, move |session, ctx, id| {
            actions::set_leverage(session, ctx, id, asset, is_cross, leverage)
        })
    }
}

/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_asset_count(engine: *mut PcEngine) -> i32 {
    guard(-1, || unsafe { engine.as_ref() }.map_or(-1, |engine| engine.ctx.registry.len() as i32))
}

/// # Safety
/// `engine` is null or live; each out-pointer is null or writable (`name_out` for `cap` bytes).
#[no_mangle]
pub unsafe extern "C" fn pc_asset_info(
    engine: *mut PcEngine,
    asset: u32,
    name_out: *mut c_char,
    cap: u32,
    sz_decimals: *mut u8,
    max_leverage: *mut u32,
    only_isolated: *mut u8,
    is_delisted: *mut u8,
) -> i32 {
    guard(-1, || {
        let Some(info) = (unsafe { engine.as_ref() }).and_then(|e| e.ctx.registry.info(asset)) else {
            return -1;
        };
        unsafe {
            if !name_out.is_null() && cap > 0 {
                write_c_string(truncated(&info.name, cap as usize - 1), name_out, cap);
            }
            if let Some(out) = sz_decimals.as_mut() {
                *out = info.sz_decimals;
            }
            if let Some(out) = max_leverage.as_mut() {
                *out = info.max_leverage;
            }
            if let Some(out) = only_isolated.as_mut() {
                *out = info.only_isolated as u8;
            }
            if let Some(out) = is_delisted.as_mut() {
                *out = info.is_delisted as u8;
            }
        }
        0
    })
}

/// Opens the keystore and builds the session. Runs on a blocking thread: the Argon2id
/// derivation takes seconds by design.
pub(crate) fn unlock_keystore(mainnet: bool, path: &str, passphrase: &str) -> Result<Session, String> {
    let keystore = Keystore::read(path).ok_or_else(|| format!("cannot read the keystore at {path}"))?;
    let network = if mainnet { "mainnet" } else { "testnet" };
    if keystore.network != network {
        return Err(format!("this keystore is for {}, but parsec is running on {network}", keystore.network));
    }
    if actions::now_ms() >= keystore.valid_until_ms {
        return Err("the agent key has expired; reset the account and connect it again".to_string());
    }
    let master = crate::signer::parse_address(&keystore.master_address)
        .ok_or("the keystore's master address is malformed")?;
    let secret = keystore.open(passphrase).map_err(|e| e.to_string())?;
    Ok(Session::new(mainnet, master, secret))
}

/// Unlocks in the background. `pc_auth_status` reports UNLOCKING until it settles; success
/// installs the session and starts the user socket.
fn spawn_unlock(engine: &PcEngine, path: String, passphrase: Zeroizing<String>) {
    engine.auth_status.store(PC_AUTH_UNLOCKING, Ordering::Release);
    let (ctx, slot, status, mainnet) =
        (engine.ctx.clone(), engine.session.clone(), engine.auth_status.clone(), engine.mainnet);
    let last_error = engine.last_error.clone();
    engine.runtime.spawn(async move {
        let unlock = tokio::task::spawn_blocking(move || unlock_keystore(mainnet, &path, &passphrase));
        let outcome = unlock.await.unwrap_or_else(|_| Err("the keystore unlock task failed".to_string()));
        match (outcome, slot.write()) {
            (Ok(session), Ok(mut slot)) => {
                let master = session.master_address();
                *slot = Some(Arc::new(session));
                drop(slot);
                status.store(PC_AUTH_UNLOCKED, Ordering::Release);
                ctx.events.push(PcEvent::error(0, "agent keystore unlocked", 0));
                tokio::spawn(user_ws::run(ctx, master, mainnet));
            }
            (outcome, _) => {
                let message = outcome.err().unwrap_or_else(|| "session state is unavailable".to_string());
                // Stored before the status flips, so whoever sees FAILED can read the reason.
                lock(&last_error).clone_from(&message);
                status.store(PC_AUTH_FAILED, Ordering::Release);
                ctx.events.push(PcEvent::error(-10, &message, 0));
            }
        }
    });
}

/// `PC_AUTH_*`. A keystore whose cleartext expiry has passed reports EXPIRED before any
/// passphrase is asked for, so the UI can offer a reset instead of a doomed unlock.
///
/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_auth_status(engine: *mut PcEngine) -> i32 {
    guard(-1, || {
        let Some(engine) = (unsafe { engine.as_ref() }) else { return -1 };
        let status = engine.auth_status.load(Ordering::Acquire);
        if !matches!(status, PC_AUTH_LOCKED | PC_AUTH_FAILED) {
            return status as i32;
        }
        let valid_until = engine.keystore_valid_until.load(Ordering::Relaxed);
        if lock(&engine.keystore_path).is_none() {
            PC_AUTH_NO_KEYSTORE as i32
        } else if valid_until > 0 && actions::now_ms() >= valid_until {
            PC_AUTH_EXPIRED as i32
        } else {
            status as i32
        }
    })
}

/// Starts an unlock and returns at once; poll `pc_auth_status` for the outcome. The
/// passphrase buffer is wiped before this returns, whatever happens.
///
/// # Safety
/// `engine` is null or live; `passphrase` is null or a writable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pc_unlock(engine: *mut PcEngine, passphrase: *mut c_char) -> i32 {
    let result = guard(-1, || {
        let (Some(engine), Some(passphrase)) = (unsafe { engine.as_ref() }, unsafe { c_str(passphrase) })
        else {
            return -1;
        };
        if engine.is_signed_in() {
            return -1;
        }
        let Some(path) = lock(&engine.keystore_path).clone() else {
            return engine.fail("no account is connected yet");
        };
        spawn_unlock(engine, path, Zeroizing::new(passphrase.to_owned()));
        0
    });
    unsafe { wipe(passphrase) };
    result
}

/// Points the engine at a keystore written after startup (the connect flow). Refused once
/// signed in: swapping the account under live orders is never what anyone means.
///
/// # Safety
/// `engine` is null or live; `path` is null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn pc_set_keystore_path(engine: *mut PcEngine, path: *const c_char) -> i32 {
    guard(-1, || {
        let (Some(engine), Some(path)) = (unsafe { engine.as_ref() }, unsafe { c_str(path) }) else {
            return -1;
        };
        if engine.is_signed_in() || !Path::new(path).is_file() {
            return -1;
        }
        engine.set_keystore(Some(path.to_owned()));
        0
    })
}

/// Deletes the configured keystore and both networks' default keystores beside it, so the
/// next status is NO_KEYSTORE and onboarding reopens. Returns how many files were removed.
/// Nothing is revoked at the venue: the old agent stays approved until it expires.
///
/// # Safety
/// `engine` is null or live.
#[no_mangle]
pub unsafe extern "C" fn pc_reset_accounts(engine: *mut PcEngine) -> i32 {
    guard(-1, || {
        let Some(engine) = (unsafe { engine.as_ref() }) else { return -1 };
        if engine.is_signed_in() {
            return engine.fail("cannot reset while an account is unlocked; restart parsec first");
        }
        let mut targets: Vec<PathBuf> = Vec::new();
        if let Some(path) = lock(&engine.keystore_path).as_deref().map(PathBuf::from) {
            if let Some(dir) = path.parent() {
                targets.extend(["keystore-mainnet.json", "keystore-testnet.json"].map(|name| dir.join(name)));
            }
            targets.push(path);
        }
        targets.sort();
        targets.dedup();
        let mut removed = 0;
        for target in &targets {
            match std::fs::remove_file(target) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return engine.fail(format!("could not delete {}: {error}", target.display())),
            }
        }
        engine.set_keystore(None);
        engine.ctx.events.push(PcEvent::error(0, "local keystores deleted", 0));
        removed
    })
}

/// Reads a keystore's cleartext header without unlocking it, so a dialog can show which
/// account and network a passphrase is about to open.
///
/// # Safety
/// `path` is null or NUL-terminated; each out-pointer is null or writable.
#[no_mangle]
pub unsafe extern "C" fn pc_keystore_peek(
    path: *const c_char,
    master_out: *mut c_char,
    master_cap: u32,
    valid_until_ms: *mut u64,
    is_mainnet: *mut bool,
) -> i32 {
    guard(-1, || {
        let Some(keystore) = unsafe { c_str(path) }.and_then(Keystore::read) else { return -1 };
        unsafe {
            if !master_out.is_null() && write_c_string(&keystore.master_address, master_out, master_cap) < 0 {
                return -1;
            }
            if let Some(out) = valid_until_ms.as_mut() {
                *out = keystore.valid_until_ms;
            }
            if let Some(out) = is_mainnet.as_mut() {
                *out = keystore.network == "mainnet";
            }
        }
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    const DAY_MS: u64 = 86_400_000;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("parsec-{tag}-{}-{}", std::process::id(), monotonic_ns()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A real (token-cost) keystore for agent key [21; 32] on `network`.
    fn write_keystore(path: &Path, network: &str, valid_until_ms: u64, passphrase: &str) {
        let keystore = Keystore::seal(
            network,
            "0x000000000000000000000000000000000000dEaD".into(),
            "0x000000000000000000000000000000000000beef".into(),
            "parsec-test".into(),
            valid_until_ms,
            0,
            &[21; 32],
            passphrase,
        )
        .unwrap();
        std::fs::write(path, serde_json::to_string(&keystore).unwrap()).unwrap();
    }

    fn engine(keystore: &str) -> *mut PcEngine {
        let mut config = PcConfig {
            abi_version: PC_ABI_VERSION,
            mainnet: false,
            keystore_path: [0; 512],
            event_queue_capacity: 256,
            io_worker_threads: 1,
        };
        for (slot, byte) in config.keystore_path.iter_mut().zip(keystore.bytes()) {
            *slot = byte as c_char;
        }
        let engine = unsafe { pc_engine_create(&config) };
        assert!(!engine.is_null());
        engine
    }

    fn secret(text: &str) -> Vec<c_char> {
        CString::new(text).unwrap().into_bytes_with_nul().into_iter().map(|b| b as c_char).collect()
    }

    fn status(engine: *mut PcEngine) -> u8 {
        unsafe { pc_auth_status(engine) as u8 }
    }

    #[test]
    fn an_engine_built_for_another_abi_is_refused() {
        let mut config: PcConfig = unsafe { std::mem::zeroed() };
        config.abi_version = PC_ABI_VERSION + 1;
        assert!(unsafe { pc_engine_create(&config) }.is_null());
        assert!(unsafe { pc_engine_create(ptr::null()) }.is_null());
    }

    #[test]
    fn without_a_keystore_file_nothing_can_be_unlocked() {
        for path in ["", "/nonexistent/parsec/keystore.json"] {
            let engine = engine(path);
            assert_eq!(status(engine), PC_AUTH_NO_KEYSTORE);
            let mut passphrase = secret("anything");
            assert_eq!(unsafe { pc_unlock(engine, passphrase.as_mut_ptr()) }, -1);
            assert!(passphrase.iter().all(|c| *c == 0), "wiped even when refused");
            assert_eq!(unsafe { pc_reset_accounts(engine) }, 0);
            unsafe { pc_engine_destroy(engine) };
        }
    }

    #[test]
    fn a_wrong_passphrase_fails_and_wipes_the_buffer_and_the_right_one_opens_the_session() {
        let dir = temp_dir("unlock");
        let path = dir.join("keystore-testnet.json");
        write_keystore(&path, "testnet", actions::now_ms() + DAY_MS, "right");
        let path = path.to_str().unwrap();

        let engine = engine(path);
        assert_eq!(status(engine), PC_AUTH_LOCKED);
        let mut wrong = secret("wrong");
        assert_eq!(unsafe { pc_unlock(engine, wrong.as_mut_ptr()) }, 0);
        assert!(wrong.iter().all(|c| *c == 0), "passphrase left in the caller's buffer");
        let settled = (0..400).find_map(|_| {
            std::thread::sleep(Duration::from_millis(25));
            Some(status(engine)).filter(|s| *s != PC_AUTH_UNLOCKING)
        });
        assert_eq!(settled, Some(PC_AUTH_FAILED));
        let mut reason = [0 as c_char; 96];
        assert!(unsafe { pc_last_error(engine, reason.as_mut_ptr(), 96) } > 0);
        let reason = unsafe { CStr::from_ptr(reason.as_ptr()) }.to_str().unwrap();
        assert!(reason.contains("wrong passphrase"), "{reason}");
        unsafe { pc_engine_destroy(engine) };

        // The success path is checked below the FFI so the test never opens a user socket.
        let session = unlock_keystore(false, path, "right").unwrap();
        assert_eq!(session.master_address(), "0x000000000000000000000000000000000000dead");
        assert!(unlock_keystore(false, path, "wrong").unwrap_err().contains("wrong passphrase"));
        assert!(unlock_keystore(true, path, "right").unwrap_err().contains("testnet"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_expired_keystore_reports_expired_and_cannot_be_unlocked() {
        let dir = temp_dir("expired");
        let path = dir.join("keystore-testnet.json");
        write_keystore(&path, "testnet", actions::now_ms() - 1, "pass");
        let engine = engine(path.to_str().unwrap());
        assert_eq!(status(engine), PC_AUTH_EXPIRED);
        assert!(unlock_keystore(false, path.to_str().unwrap(), "pass").unwrap_err().contains("expired"));

        let (mut master, mut valid_until, mut is_mainnet) = ([0 as c_char; 43], 0u64, true);
        let c_path = CString::new(path.to_str().unwrap()).unwrap();
        let mut peek = |master: *mut c_char, cap| unsafe {
            pc_keystore_peek(c_path.as_ptr(), master, cap, &mut valid_until, &mut is_mainnet)
        };
        assert_eq!(peek(master.as_mut_ptr(), 8), -1, "an address is never truncated");
        assert_eq!(peek(master.as_mut_ptr(), 43), 0);
        assert!(!is_mainnet && valid_until > 0);
        assert_eq!(unsafe { c_str(master.as_ptr()) }, Some("0x000000000000000000000000000000000000dEaD"));

        assert_eq!(unsafe { pc_reset_accounts(engine) }, 1);
        assert_eq!(status(engine), PC_AUTH_NO_KEYSTORE);
        unsafe { pc_engine_destroy(engine) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_deletes_both_networks_keystores_and_a_new_one_can_be_adopted() {
        let dir = temp_dir("reset");
        let (testnet, mainnet) = (dir.join("keystore-testnet.json"), dir.join("keystore-mainnet.json"));
        write_keystore(&testnet, "testnet", actions::now_ms() + DAY_MS, "pass");
        write_keystore(&mainnet, "mainnet", actions::now_ms() + DAY_MS, "pass");

        let engine = engine(testnet.to_str().unwrap());
        assert_eq!(status(engine), PC_AUTH_LOCKED);
        assert_eq!(unsafe { pc_reset_accounts(engine) }, 2);
        assert!(!testnet.exists() && !mainnet.exists());
        assert_eq!(status(engine), PC_AUTH_NO_KEYSTORE);

        let c_path = CString::new(testnet.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { pc_set_keystore_path(engine, c_path.as_ptr()) }, -1, "no file yet");
        write_keystore(&testnet, "testnet", actions::now_ms() + DAY_MS, "pass");
        assert_eq!(unsafe { pc_set_keystore_path(engine, c_path.as_ptr()) }, 0);
        assert_eq!(status(engine), PC_AUTH_LOCKED);
        unsafe { pc_engine_destroy(engine) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requests_without_a_session_fail_through_the_event_queue() {
        let engine = engine("");
        let id = unsafe { pc_cancel_all(engine) };
        assert!(id > 0);
        let mut events: [PcEvent; 8] = unsafe { std::mem::zeroed() };
        let refused = (0..200).find_map(|_| {
            let n = unsafe { pc_poll(engine, events.as_mut_ptr(), 8, 10_000_000) };
            events[..n.max(0) as usize].iter().find(|e| e.req_id == id).copied()
        });
        let refused = refused.expect("the refusal never arrived");
        assert_eq!((refused.kind, unsafe { refused.u.error.code }), (PC_EV_ERROR, -2));
        assert_eq!(unsafe { pc_poll(engine, ptr::null_mut(), 8, 0) }, -1);
        unsafe { pc_engine_destroy(engine) };
    }
}
