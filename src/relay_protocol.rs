//! Shared `rtgit-relay/1` protocol types.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const RELAY_PROTOCOL: &str = "rtgit-relay/1";
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_CLOCK_SKEW_SECONDS: i64 = 300;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Frame {
    Hello {
        protocol: String,
        repository_id: String,
        participant_id: String,
        client_nonce: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_seq: Option<u64>,
    },
    Challenge {
        relay_nonce: String,
        issued_at: String,
        repository_id: String,
    },
    Auth {
        signature: String,
    },
    Welcome {
        head_seq: u64,
        heartbeat_ms: u64,
        lease_ms: u64,
        capabilities: Vec<String>,
    },
    Resume {
        after_seq: u64,
    },
    Event {
        repository_id: String,
        participant_id: String,
        seq: u64,
        event_id: String,
        received_at: String,
        #[serde(default)]
        ephemeral: bool,
        payload: Value,
    },
    Ack {
        seq: u64,
    },
    Ping {
        nonce: String,
    },
    Pong {
        nonce: String,
    },
    Error {
        code: String,
        message: String,
    },
}

impl Frame {
    pub fn encode(&self) -> anyhow::Result<String> {
        let text = serde_json::to_string(self)?;
        if text.len() > MAX_FRAME_BYTES {
            anyhow::bail!("relay frame exceeds {} bytes", MAX_FRAME_BYTES);
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> anyhow::Result<Frame> {
        if text.len() > MAX_FRAME_BYTES {
            anyhow::bail!("relay frame exceeds {} bytes", MAX_FRAME_BYTES);
        }
        Ok(serde_json::from_str(text)?)
    }
}

/// Exact bytes signed by the client during challenge-response.
pub fn auth_message(
    repository_id: &str,
    relay_nonce: &str,
    client_nonce: &str,
    issued_at: &str,
) -> Vec<u8> {
    format!("{RELAY_PROTOCOL}\n{repository_id}\n{relay_nonce}\n{client_nonce}\n{issued_at}")
        .into_bytes()
}

pub fn url_host(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    let host = authority.rsplit('@').next()?;
    if host.starts_with('[') {
        return host.split(']').next().map(|value| &value[1..]);
    }
    host.split(':').next()
}

pub fn is_loopback_url(url: &str) -> bool {
    url_host(url).is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host == "127.0.0.1"
            || host == "::1"
            || host == "[::1]"
    })
}

pub fn is_secure_url(url: &str) -> bool {
    url.starts_with("wss://")
}

pub fn validate_relay_url(url: &str, require_tls_for_cloud: bool) -> anyhow::Result<()> {
    if !(url.starts_with("ws://") || url.starts_with("wss://")) {
        anyhow::bail!("relay URL must start with ws:// or wss://: {url}");
    }
    if require_tls_for_cloud && !is_loopback_url(url) && !is_secure_url(url) {
        anyhow::bail!("non-loopback relay {url} must use wss://");
    }
    Ok(())
}
