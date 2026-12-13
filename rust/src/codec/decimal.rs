//! Fixed-point decimals at 1e8, the scale shared with the C++ core.
pub const SCALE: i64 = 100_000_000;

/// Parses a decimal string to 1e8 fixed point. Digits past the 8th are rounded half away from
/// zero (the venue sends some statistics with 10); anything that is not a plain decimal, or
/// does not fit, is `None`.
pub fn parse_scaled(input: &str) -> Option<i64> {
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
    let mut frac: i64 = if kept.is_empty() {
        0
    } else {
        kept.parse::<i64>().ok()? * 10_i64.pow((8 - kept.len()) as u32)
    };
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

/// `parse_scaled`, with 0 for anything unparseable -- for display values off the wire.
pub fn scaled(input: &str) -> i64 {
    parse_scaled(input).unwrap_or(0)
}

/// The shortest decimal string for a 1e8 value. Trailing zeros are stripped because the venue
/// hashes the string form: "1900.50" and "1900.5" sign differently.
pub fn scaled_to_string(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    let (whole, frac) = (magnitude / SCALE as u64, magnitude % SCALE as u64);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{frac:08}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_round_trips() {
        for (text, value) in [
            ("113377.0", 11_337_700_000_000),
            ("0", 0),
            ("-0", 0),
            ("0.00001", 1000),
            ("-1.2", -120_000_000),
            (".5", 50_000_000),
            ("+7", 700_000_000),
        ] {
            assert_eq!(parse_scaled(text), Some(value));
            assert_eq!(parse_scaled(&scaled_to_string(value)), Some(value));
        }
        assert_eq!(scaled_to_string(190_050_000_000), "1900.5");
    }

    #[test]
    fn rounds_past_the_eighth_decimal_half_away_from_zero() {
        // Real 10-decimal statistics off the wire.
        assert_eq!(parse_scaled("0.0000189066"), Some(1891));
        assert_eq!(parse_scaled("368211.7243199999"), Some(36_821_172_432_000));
        assert_eq!(parse_scaled("0.000000004"), Some(0));
        assert_eq!(parse_scaled("-0.000000005"), Some(-1));
        assert_eq!(parse_scaled("0.999999995"), Some(100_000_000));
    }

    #[test]
    fn rejects_garbage_and_overflow() {
        for text in ["", "-", ".", "1.2.3", "1e5", "abc", "99999999999999999999"] {
            assert_eq!(parse_scaled(text), None, "{text:?}");
        }
        assert_eq!(scaled("not-a-number"), 0);
    }

    #[test]
    fn fuzz_never_panics_and_round_trips() {
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let alphabet = b"0123456789.-+ ";
        for _ in 0..20_000 {
            let text: String = (0..next() % 24)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize] as char)
                .collect();
            if let Some(value) = parse_scaled(&text) {
                assert_eq!(parse_scaled(&scaled_to_string(value)), Some(value));
            }
        }
    }
}
