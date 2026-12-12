//! `rtgit-relay/1` authenticated, per-repository relay.

use crate::announce::{self, Announcement};
use crate::model::Sessions;
use crate::relay_protocol::{Frame, MAX_CLOCK_SKEW_SECONDS, RELAY_PROTOCOL, auth_message};
use crate::validate::State;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

const OUTBOUND_QUEUE: usize = 64;
const RATE_CAPACITY: f64 = 40.0;
const RATE_REFILL_PER_SEC: f64 = 10.0;

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub bind: String,
    pub repo_root: PathBuf,
    pub auth_token_env: Option<String>,
    pub max_connections: usize,
    pub buffer_size: usize,
}

#[derive(Debug, Clone)]
struct StoredEvent {
    seq: u64,
    event_id: String,
    participant_id: String,
    received_at: String,
    payload: serde_json::Value,
}

struct Room {
    repository_id: String,
    buffer: Mutex<VecDeque<StoredEvent>>,
    seen: Mutex<HashSet<String>>,
    next_seq: AtomicU64,
    subscribers: Mutex<Vec<Subscriber>>,
    presence: Mutex<HashMap<String, usize>>,
    buffer_size: usize,
}

struct Subscriber {
    frames: mpsc::Sender<Frame>,
    evict: mpsc::Sender<()>,
}

struct Shared {
    room: Room,
    repo_root: PathBuf,
    sessions: Sessions,
    auth_token: Option<String>,
    permits: Arc<Semaphore>,
    ip_buckets: Mutex<HashMap<IpAddr, Bucket>>,
}

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

impl Bucket {
    fn new() -> Self {
        Self {
            tokens: RATE_CAPACITY,
            last: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * RATE_REFILL_PER_SEC).min(RATE_CAPACITY);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

pub fn serve(options: ServeOptions) -> Result<()> {
    let state = State::load(&options.repo_root).with_context(|| {
        format!(
            "loading .rtgit from relay repo root {}",
            options.repo_root.display()
        )
    })?;
    let auth_token = options
        .auth_token_env
        .as_deref()
        .and_then(|name| std::env::var(name).ok())
        .filter(|value| !value.is_empty());
    let shared = Arc::new(Shared {
        room: Room {
            repository_id: state.config.repository_id.clone(),
            buffer: Mutex::new(VecDeque::new()),
            seen: Mutex::new(HashSet::new()),
            next_seq: AtomicU64::new(1),
            subscribers: Mutex::new(Vec::new()),
            presence: Mutex::new(HashMap::new()),
            buffer_size: options.buffer_size,
        },
        repo_root: options.repo_root.clone(),
        sessions: state.config.sessions.clone(),
        auth_token,
        permits: Arc::new(Semaphore::new(options.max_connections)),
        ip_buckets: Mutex::new(HashMap::new()),
    });

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move { serve_async(&options.bind, shared).await })
}

async fn serve_async(bind: &str, shared: Arc<Shared>) -> Result<()> {
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    let address = listener.local_addr()?;
    println!(
        "RTGit relay listening on {address} (repository {})",
        shared.room.repository_id
    );

    loop {
        let (stream, peer) = listener.accept().await?;
        let permit = match shared.permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                drop(stream);
                continue;
            }
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(error) = handle_connection(stream, peer, shared).await {
                eprintln!("relay connection {peer} closed: {error:#}");
            }
        });
    }
}

async fn handle_connection(
    stream: tokio::net::TcpStream,
    peer: SocketAddr,
    shared: Arc<Shared>,
) -> Result<()> {
    {
        let mut buckets = shared.ip_buckets.lock().unwrap();
        let bucket = buckets.entry(peer.ip()).or_insert_with(Bucket::new);
        if !bucket.take() {
            bail!("per-IP connection rate exceeded");
        }
    }

    let auth_token = shared.auth_token.clone();
    let callback = move |request: &Request, response: Response| {
        if let Some(expected) = &auth_token {
            let provided = request
                .headers()
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
                .unwrap_or("");
            if provided != expected {
                let mut denied = ErrorResponse::new(Some("unauthorized".into()));
                *denied.status_mut() = StatusCode::UNAUTHORIZED;
                return Err(denied);
            }
        }
        Ok(response)
    };
    let socket = tokio_tungstenite::accept_hdr_async(stream, callback)
        .await
        .context("websocket upgrade rejected")?;
    let (mut sink, mut source) = socket.split();

    let hello = read_frame(&mut source, Duration::from_secs(10))
        .await?
        .context("connection closed before hello")?;
    let (repository_id, participant_id, client_nonce, after_seq) = match hello {
        Frame::Hello {
            protocol,
            repository_id,
            participant_id,
            client_nonce,
            after_seq,
        } => {
            if protocol != RELAY_PROTOCOL {
                send_error(&mut sink, "protocol_mismatch", "unsupported relay protocol").await?;
                bail!("protocol mismatch");
            }
            (repository_id, participant_id, client_nonce, after_seq)
        }
        _ => {
            send_error(&mut sink, "bad_frame", "expected hello").await?;
            bail!("expected hello");
        }
    };
    if repository_id != shared.room.repository_id {
        send_error(&mut sink, "repo_mismatch", "unknown repository").await?;
        bail!("repository mismatch");
    }

    let state = State::load(&shared.repo_root)?;
    let participant = state
        .registry
        .participants
        .iter()
        .find(|participant| participant.participant_id == participant_id)
        .cloned();
    let join_only = match participant {
        Some(ref participant) => {
            if participant.status != crate::model::RegistryStatus::Active || !participant.confirmed
            {
                send_error(
                    &mut sink,
                    "unauthorized",
                    "participant is not active and confirmed",
                )
                .await?;
                bail!("inactive participant");
            }
            false
        }
        None if self_join_allowed(&shared.repo_root) => true,
        None => {
            send_error(&mut sink, "unauthorized", "unknown participant").await?;
            bail!("unknown participant");
        }
    };

    let relay_nonce = format!("{}", ulid::Ulid::new());
    let issued_at = now_string();
    send_frame(
        &mut sink,
        &Frame::Challenge {
            relay_nonce: relay_nonce.clone(),
            issued_at: issued_at.clone(),
            repository_id: repository_id.clone(),
        },
    )
    .await?;

    let auth = read_frame(&mut source, Duration::from_secs(10))
        .await?
        .context("connection closed before auth")?;
    let signature = match auth {
        Frame::Auth { signature } => signature,
        _ => {
            send_error(&mut sink, "bad_frame", "expected auth").await?;
            bail!("expected auth");
        }
    };
    let message = auth_message(&repository_id, &relay_nonce, &client_nonce, &issued_at);
    let authenticated = match &participant {
        Some(participant) => {
            announce::verify_participant_bytes(participant, &message, &signature).unwrap_or(false)
        }
        None => !signature.trim().is_empty(),
    };
    if !authenticated {
        send_error(&mut sink, "unauthorized", "challenge signature is invalid").await?;
        bail!("invalid challenge signature");
    }
    if join_only {
        eprintln!("relay admitted join-only participant {participant_id}");
    }

    let head_seq = shared
        .room
        .next_seq
        .load(Ordering::SeqCst)
        .saturating_sub(1);
    send_frame(
        &mut sink,
        &Frame::Welcome {
            head_seq,
            heartbeat_ms: shared.sessions.heartbeat_ms,
            lease_ms: shared.sessions.lease_ms,
            capabilities: if join_only {
                vec!["event".into(), "ack".into(), "ping".into()]
            } else {
                vec![
                    "event".into(),
                    "resume".into(),
                    "ack".into(),
                    "ping".into(),
                    "presence".into(),
                ]
            },
        },
    )
    .await?;

    if let Some(after) = after_seq {
        match replay_frames(&shared.room, after) {
            Ok(frames) => {
                for frame in frames {
                    send_frame(&mut sink, &frame).await?;
                }
            }
            Err(code) => {
                send_error(&mut sink, code, "replay window exhausted; run git fetch").await?;
                bail!("resync required");
            }
        }
    }

    *shared
        .room
        .presence
        .lock()
        .unwrap()
        .entry(participant_id.clone())
        .or_insert(0) += 1;

    let (tx, mut rx) = mpsc::channel::<Frame>(OUTBOUND_QUEUE);
    let (evict_tx, mut evict_rx) = mpsc::channel::<()>(1);
    shared.room.subscribers.lock().unwrap().push(Subscriber {
        frames: tx.clone(),
        evict: evict_tx,
    });
    let writer = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let Ok(text) = frame.encode() else {
                continue;
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    let lease = Duration::from_millis(shared.sessions.lease_ms.max(5_000));
    let heartbeat = Duration::from_millis(shared.sessions.heartbeat_ms.max(1_000));
    let mut ticker = tokio::time::interval(heartbeat);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut bucket = Bucket::new();
    let mut last_pong = Instant::now();

    let result: Result<()> = async {
        loop {
            tokio::select! {
                _ = evict_rx.recv() => {
                    // The outbound queue overflowed: evict this slow consumer
                    // rather than letting it fall silently behind.
                    break;
                }
                _ = ticker.tick() => {
                    let nonce = format!("{}", ulid::Ulid::new());
                    if tx.send(Frame::Ping { nonce }).await.is_err() {
                        break;
                    }
                    if last_pong.elapsed() > lease {
                        let _ = tx.send(Frame::Error { code: "lease_expired".into(), message: "no pong within lease".into() }).await;
                        break;
                    }
                }
                message = tokio::time::timeout(lease, source.next()) => {
                    let message = match message {
                        Ok(Some(Ok(message))) => message,
                        Ok(Some(Err(error))) => return Err(anyhow!(error)),
                        Ok(None) => break,
                        Err(_) => break,
                    };
                    match message {
                        Message::Text(text) => {
                            let frame = Frame::decode(&text)?;
                            match frame {
                                Frame::Pong { .. } => last_pong = Instant::now(),
                                Frame::Ping { nonce } => { let _ = tx.send(Frame::Pong { nonce }).await; }
                                Frame::Resume { after_seq } => {
                                    match replay_frames(&shared.room, after_seq) {
                                        Ok(frames) => { for frame in frames { let _ = tx.send(frame).await; } }
                                        Err(code) => {
                                            let _ = tx.send(Frame::Error { code: code.into(), message: "replay window exhausted; run git fetch".into() }).await;
                                            break;
                                        }
                                    }
                                }
                                Frame::Event { repository_id, participant_id: event_participant, event_id, payload, .. } => {
                                    if !bucket.take() {
                                        let _ = tx.send(Frame::Error { code: "rate_limited".into(), message: "event rate exceeded".into() }).await;
                                        break;
                                    }
                                    if repository_id != shared.room.repository_id {
                                        let _ = tx.send(Frame::Error { code: "repo_mismatch".into(), message: "event repository mismatch".into() }).await;
                                        continue;
                                    }
                                    if event_participant != participant_id {
                                        let _ = tx.send(Frame::Error { code: "unauthorized".into(), message: "participant mismatch".into() }).await;
                                        continue;
                                    }
                                    match accept_event(&shared.room, &state, &participant_id, event_id, &payload, join_only) {
                                        Ok(seq) => {
                                            let _ = tx.send(Frame::Ack { seq }).await;
                                            if join_only {
                                                break;
                                            }
                                        }
                                        Err((code, message)) => {
                                            let _ = tx.send(Frame::Error { code: code.into(), message }).await;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        Message::Ping(data) => {
                            last_pong = Instant::now();
                            let _ = tx.send(Frame::Pong { nonce: String::from_utf8_lossy(&data).to_string() }).await;
                        }
                        Message::Pong(_) => last_pong = Instant::now(),
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
    .await;

    shared
        .room
        .subscribers
        .lock()
        .unwrap()
        .retain(|subscriber| !subscriber.frames.same_channel(&tx));
    let remaining = {
        let mut presence = shared.room.presence.lock().unwrap();
        if let Some(count) = presence.get_mut(&participant_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                presence.remove(&participant_id);
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if remaining {
        broadcast_ephemeral_closed(&shared.room, &participant_id);
    }
    drop(tx);
    let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
    result
}

fn accept_event(
    room: &Room,
    state: &State,
    participant_id: &str,
    event_id: String,
    payload: &serde_json::Value,
    join_only: bool,
) -> std::result::Result<u64, (&'static str, String)> {
    if event_id.is_empty() || event_id.len() > 200 {
        return Err(("bad_envelope", "event_id is missing or too long".into()));
    }
    if room.seen.lock().unwrap().contains(&event_id) {
        return Err(("duplicate_event", "event_id was already accepted".into()));
    }
    let announcement: Announcement = serde_json::from_value(payload.clone()).map_err(|error| {
        (
            "bad_envelope",
            format!("payload is not an announcement: {error}"),
        )
    })?;
    if join_only && announcement.kind != "registry.joined" {
        return Err((
            "unauthorized",
            "a join-only connection may only announce self-enrollment".into(),
        ));
    }
    if announcement.repository_id != room.repository_id {
        return Err(("repo_mismatch", "payload repository mismatch".into()));
    }
    if announcement.participant_id != participant_id {
        return Err(("unauthorized", "payload participant mismatch".into()));
    }
    let sent_at = time::OffsetDateTime::parse(
        &announcement.sent_at,
        &time::format_description::well_known::Rfc3339,
    )
    .map_err(|_| ("bad_envelope", "sent_at is not RFC3339".into()))?;
    if (sent_at - time::OffsetDateTime::now_utc())
        .whole_seconds()
        .abs()
        > MAX_CLOCK_SKEW_SECONDS
    {
        return Err(("bad_envelope", "sent_at is outside the allowed skew".into()));
    }
    if !announce::verify(state, &announcement).unwrap_or(false) {
        return Err(("unauthorized", "announcement signature is invalid".into()));
    }

    let seq = room.next_seq.fetch_add(1, Ordering::SeqCst);
    let stored = StoredEvent {
        seq,
        event_id: event_id.clone(),
        participant_id: participant_id.to_string(),
        received_at: now_string(),
        payload: payload.clone(),
    };
    {
        let mut buffer = room.buffer.lock().unwrap();
        buffer.push_back(stored.clone());
        while buffer.len() > room.buffer_size {
            if let Some(removed) = buffer.pop_front() {
                room.seen.lock().unwrap().remove(&removed.event_id);
            }
        }
    }
    room.seen.lock().unwrap().insert(event_id);
    let event = Frame::Event {
        repository_id: room.repository_id.clone(),
        participant_id: participant_id.to_string(),
        seq,
        event_id: stored.event_id,
        received_at: stored.received_at,
        ephemeral: false,
        payload: stored.payload,
    };
    broadcast(room, event);
    Ok(seq)
}

fn broadcast(room: &Room, frame: Frame) {
    let mut subscribers = room.subscribers.lock().unwrap();
    subscribers.retain(
        |subscriber| match subscriber.frames.try_send(frame.clone()) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                let _ = subscriber.evict.try_send(());
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        },
    );
}

fn broadcast_ephemeral_closed(room: &Room, participant_id: &str) {
    let event = Frame::Event {
        repository_id: room.repository_id.clone(),
        participant_id: participant_id.to_string(),
        seq: 0,
        event_id: format!("{}", ulid::Ulid::new()),
        received_at: now_string(),
        ephemeral: true,
        payload: serde_json::json!({
            "protocol": "rtgit/1",
            "kind": "session.closed",
            "repository_id": room.repository_id,
            "participant_id": participant_id,
            "sent_at": now_string(),
            "ephemeral": true,
        }),
    };
    broadcast(room, event);
}

fn replay_frames(room: &Room, after_seq: u64) -> std::result::Result<Vec<Frame>, &'static str> {
    let buffer = room.buffer.lock().unwrap();
    let oldest = buffer.front().map(|event| event.seq).unwrap_or(0);
    if after_seq + 1 < oldest {
        return Err("resync_required");
    }
    Ok(buffer
        .iter()
        .filter(|event| event.seq > after_seq)
        .map(|event| Frame::Event {
            repository_id: room.repository_id.clone(),
            participant_id: event.participant_id.clone(),
            seq: event.seq,
            event_id: event.event_id.clone(),
            received_at: event.received_at.clone(),
            ephemeral: false,
            payload: event.payload.clone(),
        })
        .collect())
}

async fn read_frame<S>(source: &mut S, timeout: Duration) -> Result<Option<Frame>>
where
    S: futures_util::Stream<
            Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
{
    loop {
        match tokio::time::timeout(timeout, source.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => return Ok(Some(Frame::decode(&text)?)),
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) => return Ok(None),
            Ok(Some(Ok(_))) => continue,
            Ok(Some(Err(error))) => return Err(anyhow!(error)),
            Err(_) => return Ok(None),
        }
    }
}

async fn send_frame<S>(sink: &mut S, frame: &Frame) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    sink.send(Message::Text(frame.encode()?.into()))
        .await
        .map_err(|error| anyhow!(error))
}

async fn send_error<S>(sink: &mut S, code: &str, message: &str) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    send_frame(
        sink,
        &Frame::Error {
            code: code.to_string(),
            message: message.to_string(),
        },
    )
    .await
}

fn self_join_allowed(repo_root: &std::path::Path) -> bool {
    let path = repo_root.join(".rtgit/join-policy.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| {
            value
                .get("agent_self_enroll")
                .and_then(|flag| flag.as_bool())
        })
        .unwrap_or(false)
}

fn now_string() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_full_outbound_queue_evicts_the_slow_consumer() {
        let room = Room {
            repository_id: "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C".into(),
            buffer: Mutex::new(VecDeque::new()),
            seen: Mutex::new(HashSet::new()),
            next_seq: AtomicU64::new(1),
            subscribers: Mutex::new(Vec::new()),
            presence: Mutex::new(HashMap::new()),
            buffer_size: 10,
        };
        let (frames, _frames_rx) = mpsc::channel(1);
        let (evict, mut evicted) = mpsc::channel(1);
        room.subscribers
            .lock()
            .unwrap()
            .push(Subscriber { frames, evict });

        let frame = Frame::Ping {
            nonce: "fill".into(),
        };
        broadcast(&room, frame.clone());
        assert_eq!(room.subscribers.lock().unwrap().len(), 1);
        broadcast(&room, frame);
        assert!(room.subscribers.lock().unwrap().is_empty());
        assert!(evicted.try_recv().is_ok(), "broadcast must signal eviction");
    }
}
