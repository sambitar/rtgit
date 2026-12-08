use crate::contract::resolve_actor;
use crate::git;
use crate::model::{Config, Sessions};
use crate::validate::State;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub struct StartOptions {
    pub environment: Option<String>,
    pub ide: Option<String>,
    pub as_participant: Option<String>,
    pub relay: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecord {
    pub participant_id: String,
    pub session_id: String,
    pub repository_id: String,
    #[serde(default)]
    pub host: HostInfo,
    pub started_at: String,
    pub last_seen: String,
    pub activity: Activity,
    pub closed: bool,
    #[serde(default)]
    pub closed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ide: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    Active,
    Idle,
}

pub fn start(root: &Path, state: &State, options: StartOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let now = now_string();
    let session_id = format!("ses_{}", ulid::Ulid::new());
    let record = SessionRecord {
        participant_id: actor.participant_id.clone(),
        session_id: session_id.clone(),
        repository_id: state.config.repository_id.clone(),
        host: HostInfo {
            environment: options.environment,
            ide: options.ide,
            hostname_id: None,
        },
        started_at: now.clone(),
        last_seen: now,
        activity: Activity::Active,
        closed: false,
        closed_at: None,
    };
    write_record(root, &record)?;
    println!("Started session {session_id} for {}", actor.participant_id);
    if let Some(relay) = crate::announce::configured_relay(state, options.relay.as_deref())
        && let Err(error) = crate::announce::publish_session(
            root,
            state,
            actor,
            &record,
            "session.declared",
            &relay,
        )
    {
        eprintln!("warning: could not publish session declaration: {error:#}");
    }
    Ok(())
}

pub fn heartbeat(
    root: &Path,
    state: &State,
    session_id: &str,
    idle: bool,
    as_participant: Option<&str>,
    relay: Option<&str>,
) -> Result<()> {
    let mut record = read_record(root, session_id)?;
    if record.closed {
        bail!("session {session_id} is closed");
    }
    let actor = resolve_actor(state, root, as_participant)?;
    if actor.participant_id != record.participant_id {
        bail!(
            "session {session_id} belongs to {}, not {}",
            record.participant_id,
            actor.participant_id
        );
    }
    record.last_seen = now_string();
    record.activity = if idle {
        Activity::Idle
    } else {
        Activity::Active
    };
    write_record(root, &record)?;
    println!("Heartbeat recorded for {session_id}");
    if let Some(relay) = crate::announce::configured_relay(state, relay)
        && let Err(error) = crate::announce::publish_session(
            root,
            state,
            actor,
            &record,
            "session.heartbeat",
            &relay,
        )
    {
        eprintln!("warning: could not publish heartbeat: {error:#}");
    }
    Ok(())
}

pub fn stop(
    root: &Path,
    state: &State,
    session_id: &str,
    as_participant: Option<&str>,
    relay: Option<&str>,
) -> Result<()> {
    let mut record = read_record(root, session_id)?;
    if record.closed {
        bail!("session {session_id} is already closed");
    }
    let actor = resolve_actor(state, root, as_participant)?;
    if actor.participant_id != record.participant_id {
        bail!(
            "session {session_id} belongs to {}, not {}",
            record.participant_id,
            actor.participant_id
        );
    }
    let now = now_string();
    record.last_seen = now.clone();
    record.closed = true;
    record.closed_at = Some(now);
    write_record(root, &record)?;
    println!("Closed session {session_id}");
    if let Some(relay) = crate::announce::configured_relay(state, relay)
        && let Err(error) =
            crate::announce::publish_session(root, state, actor, &record, "session.closed", &relay)
    {
        eprintln!("warning: could not publish session close: {error:#}");
    }
    Ok(())
}

pub fn list(root: &Path, state: &State, json: bool) -> Result<()> {
    let records = snapshot(root, &state.config.repository_id);
    let now = OffsetDateTime::now_utc();
    if json {
        let views: Vec<serde_json::Value> = records
            .iter()
            .map(|record| {
                serde_json::json!({
                    "session_id": record.session_id,
                    "participant_id": record.participant_id,
                    "started_at": record.started_at,
                    "last_seen": record.last_seen,
                    "activity": record.activity,
                    "closed": record.closed,
                    "state": derive_state(record, &state.config.sessions, now),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&views)?);
        return Ok(());
    }
    if records.is_empty() {
        println!("(no sessions)");
        return Ok(());
    }
    for record in &records {
        println!(
            "{}  {}  {}  last seen {}",
            record.session_id,
            record.participant_id,
            derive_state(record, &state.config.sessions, now),
            record.last_seen
        );
    }
    Ok(())
}

pub fn snapshot(root: &Path, repository_id: &str) -> Vec<SessionRecord> {
    let Some(dir) = sessions_dir(root) else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut records = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<SessionRecord>(&text) else {
            continue;
        };
        if record.repository_id == repository_id {
            records.push(record);
        }
    }
    records.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    records
}

pub fn live_participants(root: &Path, config: &Config) -> HashSet<String> {
    let now = OffsetDateTime::now_utc();
    snapshot(root, &config.repository_id)
        .into_iter()
        .filter(|record| {
            matches!(
                derive_state(record, &config.sessions, now),
                "active" | "idle"
            )
        })
        .map(|record| record.participant_id)
        .collect()
}

/// Return a session record only when it belongs to the participant and is
/// still active or idle (not disconnected, expired, or closed).
pub fn live_session(
    root: &Path,
    state: &State,
    session_id: &str,
    participant_id: &str,
) -> Option<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    snapshot(root, &state.config.repository_id)
        .into_iter()
        .find(|record| {
            record.session_id == session_id
                && record.participant_id == participant_id
                && matches!(
                    derive_state(record, &state.config.sessions, now),
                    "active" | "idle"
                )
        })
}

pub fn latest_live(root: &Path, state: &State, participant_id: &str) -> Option<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    snapshot(root, &state.config.repository_id)
        .into_iter()
        .filter(|record| {
            record.participant_id == participant_id
                && matches!(
                    derive_state(record, &state.config.sessions, now),
                    "active" | "idle"
                )
        })
        .max_by(|a, b| a.last_seen.cmp(&b.last_seen))
}

pub fn derive_state(
    record: &SessionRecord,
    sessions: &Sessions,
    now: OffsetDateTime,
) -> &'static str {
    if record.closed {
        return "closed";
    }
    let Ok(last_seen) = OffsetDateTime::parse(&record.last_seen, &Rfc3339) else {
        return "unknown";
    };
    let elapsed_ms = (now - last_seen).whole_milliseconds().max(0) as u64;
    if elapsed_ms > sessions.lease_ms.saturating_add(sessions.expired_ms) {
        "expired"
    } else if elapsed_ms > sessions.lease_ms {
        "disconnected"
    } else {
        match record.activity {
            Activity::Active => "active",
            Activity::Idle => "idle",
        }
    }
}

fn sessions_dir(root: &Path) -> Option<PathBuf> {
    git::git_dir_path(root, "rtgit/sessions")
}

fn record_path(root: &Path, session_id: &str) -> Result<PathBuf> {
    let dir = sessions_dir(root).context("cannot locate the Git directory")?;
    Ok(dir.join(format!("{session_id}.json")))
}

fn write_record(root: &Path, record: &SessionRecord) -> Result<()> {
    let path = record_path(root, &record.session_id)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(record)?;
    text.push('\n');
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

fn read_record(root: &Path, session_id: &str) -> Result<SessionRecord> {
    if !session_id.starts_with("ses_") {
        bail!("session id must be ses_<ULID>");
    }
    let path = record_path(root, session_id)?;
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn now_string() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::new())
}
