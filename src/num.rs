//! Every price, size and USDC amount is an i64 at 1e8, the venue's wire precision.

pub const SCALE: i64 = 100_000_000;
pub const SLIPPAGE_BPS: i64 = 500;

pub fn parse(input: &str) -> Option<i64> {
    let s = input.trim();
    let (negative, rest) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let digits = |text: &str| text.bytes().all(|c| c.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    let mut integer: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let kept = &fraction[..fraction.len().min(8)];
    let mut frac: i64 = if kept.is_empty() { 0 } else { kept.parse::<i64>().ok()? * 10_i64.pow((8 - kept.len()) as u32) };
    if fraction.as_bytes().get(8).is_some_and(|digit| *digit >= b'5') {
        frac += 1;
        if frac == SCALE {
            frac = 0;
            integer = integer.checked_add(1)?;
        }
    }
    let total = integer.checked_mul(SCALE)?.checked_add(frac)?;
    Some(if negative { -total } else { total })
}

pub fn scaled(input: &str) -> i64 {
    parse(input).unwrap_or(0)
}

pub fn input(text: &str) -> Option<i64> {
    parse(text).filter(|v| *v >= 0)
}

pub fn wire(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let (whole, frac) = (value.unsigned_abs() / SCALE as u64, value.unsigned_abs() % SCALE as u64);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    format!("{sign}{whole}.{}", format!("{frac:08}").trim_end_matches('0'))
}

pub fn mul_div(a: i64, b: i64, c: i64) -> i64 {
    if c == 0 {
        return 0;
    }
    (a as i128 * b as i128 / c as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

pub fn notional(px: i64, qty: i64) -> i64 {
    mul_div(px, qty, SCALE)
}

pub fn fixed(value: i64, decimals: usize, grouped: bool) -> String {
    let decimals = decimals.min(8);
    let divisor = 10_u64.pow(8 - decimals as u32);
    let mag = value.unsigned_abs();
    let mut whole = mag / SCALE as u64;
    let mut frac = (mag % SCALE as u64 + divisor / 2) / divisor;
    if frac >= 10_u64.pow(decimals as u32) {
        frac = 0;
        whole += 1;
    }
    let sign = if value < 0 && (whole | frac) != 0 { "-" } else { "" };
    let body = if grouped { group(whole) } else { whole.to_string() };
    if decimals == 0 { format!("{sign}{body}") } else { format!("{sign}{body}.{frac:0decimals$}") }
}

fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn px(value: i64, sz_decimals: u8) -> String {
    fixed(value, 6 - sz_decimals.min(6) as usize, false)
}

pub fn qty(value: i64, sz_decimals: u8) -> String {
    fixed(value, sz_decimals as usize, false)
}

pub fn usd(value: i64) -> String {
    dollars(value, 2)
}

pub fn usd_fine(value: i64) -> String {
    dollars(value, if value != 0 && value.unsigned_abs() < SCALE as u64 { 6 } else { 2 })
}

fn dollars(value: i64, decimals: usize) -> String {
    let text = fixed(value, decimals, true);
    match text.strip_prefix('-') {
        Some(rest) => format!("-${rest}"),
        None => format!("${text}"),
    }
}

pub fn pct(value_1e8: i64, decimals: usize) -> String {
    format!("{}%", fixed(value_1e8.saturating_mul(100), decimals, false))
}

pub fn change(from: i64, to: i64) -> i64 {
    mul_div(to - from, SCALE, from)
}

pub fn count(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    format!("{sign}{}", group(value.unsigned_abs()))
}

pub fn duration(ms: u64) -> String {
    let s = ms / 1000;
    let parts = [(s / 86400, 'd'), (s % 86400 / 3600, 'h'), (s % 3600 / 60, 'm'), (s % 60, 's')];
    let first = parts.iter().position(|(n, _)| *n != 0).unwrap_or(3);
    match parts.get(first + 1) {
        Some((n, unit)) if *n != 0 => format!("{}{} {n}{unit}", parts[first].0, parts[first].1),
        _ => format!("{}{}", parts[first].0, parts[first].1),
    }
}

pub fn clock(seconds: u64) -> String {
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn local(ms: u64) -> Option<libc::tm> {
    let seconds = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (ms != 0 && !unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null()).then_some(tm)
}

pub fn date_time(ms: u64) -> String {
    local(ms).map_or("--".into(), |t| {
        format!("{}/{}/{} - {:02}:{:02}:{:02}", t.tm_mon + 1, t.tm_mday, t.tm_year + 1900, t.tm_hour, t.tm_min, t.tm_sec)
    })
}

pub fn time_of_day(ms: u64) -> String {
    local(ms).map_or("--".into(), |t| format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec))
}


pub fn round_sz(raw: i64, sz_decimals: u8) -> i64 {
    let step = 10_i64.pow(8 - sz_decimals.min(8) as u32);
    raw / step * step
}

fn decimal_step(sz_decimals: u8) -> i64 {
    10_i64.pow(2 + sz_decimals.min(6) as u32)
}

fn sig_step(x: i64) -> i64 {
    let digits = x.unsigned_abs().checked_ilog10().unwrap_or(0) + 1;
    if digits > 5 { 10_i64.pow(digits - 5) } else { 1 }
}

#[cfg(test)]
pub fn is_valid_px(px: i64, sz_decimals: u8) -> bool {
    px > 0 && px % decimal_step(sz_decimals) == 0 && (px % SCALE == 0 || px % sig_step(px) == 0)
}

pub fn round_px(raw: i64, sz_decimals: u8, up: bool) -> i64 {
    if raw <= 0 {
        return 0;
    }
    let to = |step: i64| if up { (raw + step - 1) / step * step } else { raw / step * step };
    let step = decimal_step(sz_decimals);
    let mut candidate = to(step);
    if candidate <= 0 {
        return if up { step } else { 0 };
    }
    for _ in 0..8 {
        if candidate % SCALE == 0 || candidate % sig_step(candidate) == 0 {
            break;
        }
        let next = to(step.max(sig_step(candidate)));
        if next == candidate {
            break;
        }
        candidate = next;
    }
    candidate
}

pub fn passive_px(raw: i64, is_buy: bool, sz_decimals: u8) -> i64 {
    round_px(raw, sz_decimals, !is_buy)
}

pub fn marketable_px(reference: i64, is_buy: bool, sz_decimals: u8) -> i64 {
    let delta = mul_div(reference, SLIPPAGE_BPS, 10_000);
    round_px(if is_buy { reference + delta } else { reference - delta }, sz_decimals, is_buy)
}
