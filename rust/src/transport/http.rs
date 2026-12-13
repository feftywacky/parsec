//! `POST /info` and `POST /exchange`: one pooled, keep-alive rustls client. Request and
//! response bodies are never logged or echoed into errors -- they carry account data.
use crate::transport::backoff::Backoff;
use serde_json::Value;
use std::time::Duration;
use thiserror::Error;

const MAX_RATE_LIMIT_RETRIES: u32 = 4;

#[derive(Debug, Error)]
pub enum HttpError {
    #[error("request failed: {0}")]
    Request(String),
    #[error("rate limited (HTTP 429)")]
    RateLimited { retry_after_ms: u64 },
    #[error("venue returned HTTP {0}")]
    Status(u16),
    #[error("malformed response body")]
    Decode,
}

/// rustls ships without a default crypto provider, and both reqwest and the WebSocket
/// connector need one in place before their first handshake.
pub fn install_tls_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    base: &'static str,
}

impl HttpClient {
    pub fn new(mainnet: bool) -> Result<Self, HttpError> {
        install_tls_provider();
        let client = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(4)
            .tcp_keepalive(Duration::from_secs(60))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| HttpError::Request(e.to_string()))?;
        let base = if mainnet {
            "https://api.hyperliquid.xyz"
        } else {
            "https://api.hyperliquid-testnet.xyz"
        };
        Ok(Self { client, base })
    }

    /// One attempt. A 429 is returned, not retried, so callers decide.
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, HttpError> {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await
            .map_err(|e| HttpError::Request(e.to_string()))?;
        let status = response.status();
        if status.as_u16() == 429 {
            let retry_after_ms = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .map_or(1000, |secs| secs.saturating_mul(1000));
            return Err(HttpError::RateLimited { retry_after_ms });
        }
        if !status.is_success() {
            return Err(HttpError::Status(status.as_u16()));
        }
        response.json().await.map_err(|_| HttpError::Decode)
    }

    /// `post`, backing off and retrying on 429 only. That is safe even for a signed action:
    /// a 429 means the request never reached matching, so the same nonce cannot double-submit
    /// (a timeout gives no such guarantee and is never retried). `on_rate_limited` sees each
    /// 429's suggested wait.
    pub async fn post_with_retry(
        &self,
        path: &str,
        body: &Value,
        mut on_rate_limited: impl FnMut(u64),
    ) -> Result<Value, HttpError> {
        let mut backoff = Backoff::default();
        for attempt in 0.. {
            match self.post(path, body).await {
                Err(HttpError::RateLimited { retry_after_ms }) => {
                    on_rate_limited(retry_after_ms);
                    if attempt == MAX_RATE_LIMIT_RETRIES {
                        return Err(HttpError::RateLimited { retry_after_ms });
                    }
                    let wait = retry_after_ms.max(backoff.next_ms());
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                }
                other => return other,
            }
        }
        unreachable!("the loop returns on its last attempt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_network_flag_selects_the_base_url() {
        assert_eq!(HttpClient::new(true).unwrap().base, "https://api.hyperliquid.xyz");
        assert_eq!(
            HttpClient::new(false).unwrap().base,
            "https://api.hyperliquid-testnet.xyz"
        );
    }
}
