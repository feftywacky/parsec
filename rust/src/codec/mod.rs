pub mod decimal;
pub mod exchange;
pub mod info;

use serde_json::Value;

pub fn string<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key)?.as_str()
}

/// An integer the venue sends either as a JSON number or as a decimal string.
pub fn integer(v: &Value, key: &str) -> Option<u64> {
    let field = v.get(key)?;
    field.as_u64().or_else(|| field.as_str()?.parse().ok())
}

/// A decimal-string field at 1e8 fixed point; 0 when absent or malformed.
pub fn number(v: &Value, key: &str) -> i64 {
    string(v, key).map_or(0, decimal::scaled)
}
