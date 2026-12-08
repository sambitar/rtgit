use crate::contract::{ensure_signing_actor, resolve_actor, short_oid};
use crate::git;
use crate::keys;
use crate::model::*;
use crate::session::{Activity, HostInfo, SessionRecord};
use crate::validate::State;
use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Announcement {
    pub protocol: String,
    pub kind: String,
    pub repository_id: String,
    pub participant_id: String,
    pub session_id: String,
    pub sent_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_oid: Option<String>,
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<HostInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<Activity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "to")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(rename = "subject", default, skip_serializing_if = "Option::is_none")]
    pub subject_participant: Option<Participant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_commit: Option<String>,
    #[serde(default)]
    pub signature: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct JoinPolicy {
    #[serde(default)]
    agent_self_enroll: bool,
    #[serde(default)]
    allowed_types: Vec<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    trust: Option<Trust>,
}

impl JoinPolicy {
    fn allows(&self, participant: &Participant) -> bool {
        if !self.agent_self_enroll {
            return false;
        }
        let kind = match participant.kind {
            ParticipantType::Human => "human",
            ParticipantType::Ai => "ai",
            ParticipantType::Automation => "automation",
        };
        if !self.allowed_types.iter().any(|allowed| allowed == kind) {
            return false;
        }
        if !participant
            .capabilities
            .iter()
            .all(|capability| self.capabilities.contains(capability))
        {
            return false;
        }
        self.trust.as_ref() == Some(&participant.trust)
    }
}

pub struct CommitOptions {
    pub oid: String,
    pub relay: Option<String>,
    pub session_id: Option<String>,
    pub ref_name: Option<String>,
    pub as_participant: Option<String>,
}

pub fn configured_relay(state: &State, explicit: Option<&str>) -> Option<String> {
    explicit
        .map(str::to_string)
        .or_else(|| state.config.relays.first().cloned())
}

pub fn publish_commit(root: &Path, state: &State, options: CommitOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    if !git::commit_exists(root, &options.oid) {
        bail!("commit {} does not exist", options.oid);
    }
    if git::is_ancestor(root, &options.oid, "HEAD") != Some(true) {
        bail!("commit {} is not reachable from HEAD", options.oid);
    }

    let allowed = write_allowed_signers(&state.registry)?;
    let signature = git::signature_info(root, &options.oid, &allowed);
    let _ = fs::remove_file(&allowed);
    match signature {
        Some((status, principal, fingerprint)) => {
            if status != 'G' {
                bail!("commit is not signed, or its signature cannot be verified");
            }
            let signer_matches = principal == actor.participant_id
                || (!fingerprint.is_empty()
                    && actor
                        .keys
                        .iter()
                        .any(|key| keys::fingerprint_eq(&key.fingerprint, &fingerprint)));
            if !signer_matches {
                bail!("commit is not signed by {}", actor.participant_id);
            }
        }
        None => bail!("could not inspect the commit signature"),
    }

    let session_id = match &options.session_id {
        Some(session_id) => session_id.clone(),
        None => {
            crate::session::latest_live(root, state, &actor.participant_id)
                .context("no live session for this participant; run `rtgit session start` first")?
                .session_id
        }
    };
    let ref_name = match &options.ref_name {
        Some(name) => name.clone(),
        None => {
            let branch =
                git::current_branch(root).context("cannot determine the current branch")?;
            format!("refs/heads/{branch}")
        }
    };
    if !ref_name.starts_with("refs/heads/") {
        bail!("ref must be a branch ref");
    }

    let relay = configured_relay(state, options.relay.as_deref())
        .context("no relay configured; pass --relay or add one to config.json")?;

    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: "commit.announced".into(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id,
        sent_at: now_string(),
        commit_oid: Some(options.oid.clone()),
        ref_name: Some(ref_name),
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: None,
        contract_status: None,
        summary: None,
        to: None,
        message: None,
        thread_id: None,
        subject_participant: None,
        registry_commit: None,
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, actor, announcement)?;
    send(&relay, &signed)?;
    println!("Announced commit {} to {relay}", short_oid(&options.oid));
    Ok(())
}

pub fn publish_session(
    root: &Path,
    state: &State,
    participant: &Participant,
    record: &SessionRecord,
    kind: &str,
    relay: &str,
) -> Result<()> {
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: kind.to_string(),
        repository_id: state.config.repository_id.clone(),
        participant_id: participant.participant_id.clone(),
        session_id: record.session_id.clone(),
        sent_at: now_string(),
        commit_oid: None,
        ref_name: None,
        host: (kind == "session.declared").then(|| record.host.clone()),
        started_at: (kind == "session.declared").then(|| record.started_at.clone()),
        expires_at: None,
        activity: (kind == "session.heartbeat").then_some(record.activity),
        reason: None,
        contract_id: None,
        contract_status: None,
        summary: None,
        to: None,
        message: None,
        thread_id: None,
        subject_participant: None,
        registry_commit: None,
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, participant, announcement)?;
    send(relay, &signed)
}

pub struct EnrollmentOptions {
    pub participant_id: String,
    pub relay: Option<String>,
    pub as_participant: Option<String>,
}

pub struct NegotiationOptions {
    pub contract_id: String,
    pub to: Option<String>,
    pub message: String,
    pub proposal_commit: Option<String>,
    pub relay: Option<String>,
    pub as_participant: Option<String>,
}

pub struct AvailabilityOptions {
    pub state: String,
    pub message: Option<String>,
    pub contract_id: Option<String>,
    pub relay: Option<String>,
    pub as_participant: Option<String>,
}

pub fn publish_enrollment(root: &Path, state: &State, options: EnrollmentOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    if actor.kind != ParticipantType::Human {
        bail!("only a human participant may announce an enrollment");
    }
    let subject = state
        .registry
        .participants
        .iter()
        .find(|participant| participant.participant_id == options.participant_id)
        .with_context(|| format!("participant {} is not enrolled", options.participant_id))?;
    if subject.participant_id == actor.participant_id {
        bail!("cannot announce your own enrollment");
    }
    if subject.status != RegistryStatus::Active || !subject.confirmed {
        bail!(
            "participant {} must be active and confirmed before it is announced",
            subject.participant_id
        );
    }
    if subject.enrolled_by != actor.participant_id {
        bail!(
            "only the human who enrolled {} may announce it",
            subject.participant_id
        );
    }
    let registry_commit = git::last_commit_for_path(root, ".rtgit/registry.json")
        .context("could not find the registry commit")?;
    let relay = configured_relay(state, options.relay.as_deref())
        .context("no relay configured; pass --relay or add one to config.json")?;
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: "registry.changed".into(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id: String::new(),
        sent_at: now_string(),
        commit_oid: None,
        ref_name: None,
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: None,
        contract_status: None,
        summary: None,
        to: None,
        message: None,
        thread_id: None,
        subject_participant: Some(subject.clone()),
        registry_commit: Some(registry_commit),
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, actor, announcement)?;
    send(&relay, &signed)?;
    println!(
        "Announced enrollment of {} ({}) to {relay}",
        subject.name, subject.participant_id
    );
    Ok(())
}

pub fn publish_contract(
    root: &Path,
    state: &State,
    actor: &Participant,
    contract: &Contract,
    commit_oid: &str,
    relay: &str,
) -> Result<()> {
    let summary = format!("{} — {}", contract.intent.title, contract.intent.objective);
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: "contract.announced".into(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id: String::new(),
        sent_at: now_string(),
        commit_oid: Some(commit_oid.to_string()),
        ref_name: None,
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: Some(contract.contract_id.clone()),
        contract_status: Some(contract.status.as_str().to_string()),
        summary: Some(summary),
        to: contract.assignees.first().cloned(),
        message: None,
        thread_id: None,
        subject_participant: None,
        registry_commit: None,
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, actor, announcement)?;
    send(relay, &signed)
}

pub fn publish_negotiation(root: &Path, state: &State, options: NegotiationOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let message = options.message.trim();
    if message.is_empty() {
        bail!("negotiation message cannot be empty");
    }
    if !state
        .contracts
        .iter()
        .any(|file| file.contract.contract_id == options.contract_id)
    {
        bail!(
            "contract {} is not present in this repository",
            options.contract_id
        );
    }
    if let Some(to) = &options.to
        && to != "*"
    {
        let target = state
            .registry
            .participants
            .iter()
            .find(|participant| &participant.participant_id == to)
            .with_context(|| format!("recipient {to} is not enrolled"))?;
        if target.status != RegistryStatus::Active || !target.confirmed {
            bail!("recipient {to} is not active and confirmed");
        }
    }
    if let Some(oid) = &options.proposal_commit
        && !git::commit_exists(root, oid)
    {
        bail!("proposal commit {oid} does not exist");
    }
    let relay = configured_relay(state, options.relay.as_deref())
        .context("no relay configured; pass --relay or add one to config.json")?;
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: "negotiation.message".into(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id: String::new(),
        sent_at: now_string(),
        commit_oid: None,
        ref_name: None,
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: Some(options.contract_id.clone()),
        contract_status: None,
        summary: None,
        to: options.to.clone(),
        message: Some(message.to_string()),
        thread_id: Some(options.contract_id.clone()),
        subject_participant: None,
        registry_commit: None,
        proposal_commit: options.proposal_commit.clone(),
        signature: String::new(),
    };
    // Owner visibility: deliver the same negotiation to every active human
    // participant in addition to the addressed agent. Each copy is signed
    // separately, so recipient targeting and signature semantics are intact.
    let mut recipients: Vec<Option<String>> = vec![options.to.clone()];
    for human in &state.registry.participants {
        if human.kind != ParticipantType::Human
            || human.status != RegistryStatus::Active
            || !human.confirmed
            || human.participant_id == actor.participant_id
        {
            continue;
        }
        let id = Some(human.participant_id.clone());
        if !recipients.contains(&id) {
            recipients.push(id);
        }
    }

    for recipient in &recipients {
        let mut copy = announcement.clone();
        copy.to = recipient.clone();
        let signed = sign_envelope(root, actor, copy)?;
        send(&relay, &signed)?;
    }
    println!(
        "Sent negotiation message to {} ({} recipient(s), owners copied)",
        options.to.as_deref().unwrap_or("*"),
        recipients.len()
    );
    Ok(())
}

pub fn publish_availability(
    root: &Path,
    state: &State,
    options: AvailabilityOptions,
) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let relay = configured_relay(state, options.relay.as_deref())
        .context("no relay configured; pass --relay or add one to config.json")?;
    let kind = match options.state.as_str() {
        "available" => "worker.available",
        "busy" => "worker.busy",
        "unavailable" => "worker.unavailable",
        other => {
            bail!("unknown availability state '{other}'; expected available, busy, or unavailable")
        }
    };
    if kind == "worker.busy" && options.contract_id.is_none() {
        bail!("busy requires --contract <contract_id>");
    }
    if let Some(contract_id) = &options.contract_id
        && !state
            .contracts
            .iter()
            .any(|file| &file.contract.contract_id == contract_id)
    {
        bail!("contract {contract_id} is not present in this repository");
    }
    let message = options.message.unwrap_or_else(|| match kind {
        "worker.available" => "No fixed intent; available for handoff".to_string(),
        "worker.busy" => "Working".to_string(),
        _ => "No longer available".to_string(),
    });
    let session_id = crate::session::latest_live(root, state, &actor.participant_id)
        .map(|record| record.session_id)
        .unwrap_or_default();
    let expires_at = if kind == "worker.available" {
        Some(now_plus(300)?)
    } else {
        None
    };
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: kind.to_string(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id,
        sent_at: now_string(),
        commit_oid: None,
        ref_name: None,
        host: None,
        started_at: None,
        expires_at,
        activity: None,
        reason: None,
        contract_id: options.contract_id.clone(),
        contract_status: None,
        summary: None,
        to: None,
        message: Some(message),
        thread_id: None,
        subject_participant: None,
        registry_commit: None,
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, actor, announcement)?;
    send(&relay, &signed)?;
    println!("Announced {kind} to {relay}");
    Ok(())
}

pub struct JoinOptions {
    pub relay: Option<String>,
    pub as_participant: Option<String>,
}

pub fn publish_join(root: &Path, state: &State, options: JoinOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let policy_path = root.join(".rtgit/join-policy.json");
    let policy_text = fs::read_to_string(&policy_path)
        .context("no .rtgit/join-policy.json; self-join is not enabled")?;
    let policy: JoinPolicy =
        serde_json::from_str(&policy_text).context("parsing .rtgit/join-policy.json")?;
    if !policy.allows(actor) {
        bail!(
            "the join policy does not allow participant {}",
            actor.participant_id
        );
    }
    let registry_commit = git::last_commit_for_path(root, ".rtgit/registry.json")
        .context("could not find the registry commit")?;
    let relay = configured_relay(state, options.relay.as_deref())
        .context("no relay configured; pass --relay or add one to config.json")?;
    let announcement = Announcement {
        protocol: PROTOCOL.to_string(),
        kind: "registry.joined".into(),
        repository_id: state.config.repository_id.clone(),
        participant_id: actor.participant_id.clone(),
        session_id: String::new(),
        sent_at: now_string(),
        commit_oid: None,
        ref_name: None,
        host: None,
        started_at: None,
        expires_at: None,
        activity: None,
        reason: None,
        contract_id: None,
        contract_status: None,
        summary: Some("Self-enrolled under the open join policy".into()),
        to: None,
        message: None,
        thread_id: None,
        subject_participant: Some(actor.clone()),
        registry_commit: Some(registry_commit),
        proposal_commit: None,
        signature: String::new(),
    };
    let signed = sign_envelope(root, actor, announcement)?;
    send(&relay, &signed)?;
    println!(
        "Announced self-enrollment of {} to {relay}",
        actor.participant_id
    );
    Ok(())
}

fn verify_join(state: &State, announcement: &Announcement) -> Result<bool> {
    let Some(subject) = &announcement.subject_participant else {
        return Ok(false);
    };
    if announcement.participant_id != subject.participant_id {
        return Ok(false);
    }
    if subject.status != RegistryStatus::Active || !subject.confirmed {
        return Ok(false);
    }
    if announcement.registry_commit.is_none() {
        return Ok(false);
    }
    let policy_path = state.root.join(".rtgit/join-policy.json");
    let Ok(policy_text) = fs::read_to_string(&policy_path) else {
        return Ok(false);
    };
    let Ok(policy) = serde_json::from_str::<JoinPolicy>(&policy_text) else {
        return Ok(false);
    };
    if !policy.allows(subject) {
        return Ok(false);
    }
    let message = canonical(announcement)?;
    let sig_ok = if announcement.signature.contains("BEGIN SSH SIGNATURE") {
        verify_ssh(subject, &message, &announcement.signature)?
    } else if announcement.signature.contains("BEGIN PGP SIGNATURE") {
        verify_gpg(subject, &message, &announcement.signature)?
    } else {
        false
    };
    Ok(sig_ok)
}

pub fn sign_envelope(
    root: &Path,
    participant: &Participant,
    mut announcement: Announcement,
) -> Result<Announcement> {
    ensure_signing_actor(root, participant)?;
    announcement.signature.clear();
    let message = canonical(&announcement)?;
    announcement.signature = sign_message(root, &message)?;
    Ok(announcement)
}

pub fn verify(state: &State, announcement: &Announcement) -> Result<bool> {
    if announcement.protocol != PROTOCOL {
        return Ok(false);
    }
    if announcement.repository_id != state.config.repository_id {
        return Ok(false);
    }
    if announcement.kind == "registry.joined" {
        return verify_join(state, announcement);
    }
    let Some(participant) = state
        .registry
        .participants
        .iter()
        .find(|participant| participant.participant_id == announcement.participant_id)
    else {
        return Ok(false);
    };
    if participant.status != RegistryStatus::Active || !participant.confirmed {
        return Ok(false);
    }
    let message = canonical(announcement)?;
    let sig_ok = if announcement.signature.contains("BEGIN SSH SIGNATURE") {
        verify_ssh(participant, &message, &announcement.signature)?
    } else if announcement.signature.contains("BEGIN PGP SIGNATURE") {
        verify_gpg(participant, &message, &announcement.signature)?
    } else {
        false
    };
    if !sig_ok {
        return Ok(false);
    }

    match announcement.kind.as_str() {
        "registry.changed" => {
            if participant.kind != ParticipantType::Human {
                return Ok(false);
            }
            let Some(subject) = &announcement.subject_participant else {
                return Ok(false);
            };
            if announcement.registry_commit.is_none() {
                return Ok(false);
            }
            if subject.participant_id == participant.participant_id {
                return Ok(false);
            }
            if subject.enrolled_by != participant.participant_id {
                return Ok(false);
            }
            if subject.status != RegistryStatus::Active || !subject.confirmed {
                return Ok(false);
            }
        }
        "contract.announced" => {
            if announcement.contract_id.is_none() || announcement.commit_oid.is_none() {
                return Ok(false);
            }
        }
        "negotiation.message" => {
            if announcement
                .message
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                return Ok(false);
            }
            if announcement.contract_id.is_none() && announcement.thread_id.is_none() {
                return Ok(false);
            }
        }
        "worker.available" | "worker.busy" | "worker.unavailable" => {}
        _ => {}
    }

    if announcement.kind == "commit.announced" {
        let (Some(oid), Some(ref_name)) = (&announcement.commit_oid, &announcement.ref_name) else {
            return Ok(false);
        };
        if !ref_name.starts_with("refs/heads/") {
            return Ok(false);
        }
        if !git::commit_exists(&state.root, oid) {
            // The announcement itself is signed by the participant. Accept it
            // as a notification and verify the commit after a fetch.
            return Ok(true);
        }
        let target_ref = if git::commit_exists(&state.root, ref_name) {
            ref_name.as_str()
        } else {
            "HEAD"
        };
        if git::is_ancestor(&state.root, oid, target_ref) != Some(true) {
            return Ok(false);
        }
        let allowed = write_allowed_signers(&state.registry)?;
        let sig = git::signature_info(&state.root, oid, &allowed);
        let _ = fs::remove_file(&allowed);
        let Some((status, principal, fingerprint)) = sig else {
            return Ok(false);
        };
        if status != 'G' {
            return Ok(false);
        }
        let signer_matches = principal == participant.participant_id
            || (!fingerprint.is_empty()
                && participant
                    .keys
                    .iter()
                    .any(|key| keys::fingerprint_eq(&key.fingerprint, &fingerprint)));
        if !signer_matches {
            return Ok(false);
        }
    }

    Ok(true)
}

pub fn watch(state: &mut State, relay: &str, json: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (mut socket, _) = tokio_tungstenite::connect_async(relay)
            .await
            .with_context(|| format!("connecting to relay {relay}"))?;
        eprintln!("Watching {relay}");
        let mut seen_commits: std::collections::HashSet<(String, String)> =
            std::collections::HashSet::new();
        let mut last_seen = std::time::Instant::now();
        loop {
            let message =
                match tokio::time::timeout(std::time::Duration::from_secs(20), socket.next()).await
                {
                    Ok(Some(Ok(message))) => {
                        last_seen = std::time::Instant::now();
                        message
                    }
                    Ok(Some(Err(error))) => {
                        return Err(error).context("reading the relay socket");
                    }
                    Ok(None) => bail!("relay closed the watch connection"),
                    Err(_) => {
                        if last_seen.elapsed() > std::time::Duration::from_secs(45) {
                            bail!("relay went silent for more than 45s");
                        }
                        // Drive a ping so a half-open TCP connection is detected by
                        // the next read timeout instead of hanging forever.
                        socket
                            .send(Message::Ping(Vec::new().into()))
                            .await
                            .context("sending relay keepalive ping")?;
                        continue;
                    }
                };
            let Message::Text(text) = message else {
                if matches!(message, Message::Close(_)) {
                    break;
                }
                continue;
            };
            let Ok(announcement) = serde_json::from_str::<Announcement>(&text) else {
                continue;
            };
            if !verify(state, &announcement).unwrap_or(false) {
                eprintln!("ignored announcement with an invalid signature");
                continue;
            }
            if matches!(
                announcement.kind.as_str(),
                "registry.changed" | "registry.joined"
            ) && let Some(subject) = &announcement.subject_participant
            {
                if let Some(existing) = state
                    .registry
                    .participants
                    .iter_mut()
                    .find(|participant| participant.participant_id == subject.participant_id)
                {
                    *existing = subject.clone();
                } else {
                    state.registry.participants.push(subject.clone());
                }
                eprintln!(
                    "registry changed: {} enrolled {}; pull to persist",
                    short_oid(&announcement.participant_id),
                    subject.participant_id
                );
            }
            if announcement.kind == "commit.announced"
                && let (Some(oid), Some(ref_name)) =
                    (&announcement.commit_oid, &announcement.ref_name)
                && !seen_commits.insert((oid.clone(), ref_name.clone()))
            {
                continue;
            }
            if json {
                println!("{}", serde_json::to_string(&announcement)?);
                std::io::stdout().flush()?;
            } else {
                let line = match announcement.kind.as_str() {
                    "registry.changed" | "registry.joined" => {
                        let subject = announcement.subject_participant.as_ref();
                        format!(
                            "{} {} enrolled {} ({})",
                            announcement.kind,
                            short_oid(&announcement.participant_id),
                            subject
                                .map(|participant| participant.participant_id.as_str())
                                .unwrap_or("?"),
                            subject
                                .map(|participant| participant.name.as_str())
                                .unwrap_or("?")
                        )
                    }
                    "contract.announced" => format!(
                        "contract.announced {} {} {} {}",
                        short_oid(&announcement.participant_id),
                        announcement.contract_id.as_deref().unwrap_or("?"),
                        announcement.contract_status.as_deref().unwrap_or("?"),
                        announcement.summary.as_deref().unwrap_or("")
                    ),
                    "negotiation.message" => format!(
                        "negotiation.message {} -> {} {} {}",
                        short_oid(&announcement.participant_id),
                        announcement.to.as_deref().unwrap_or("*"),
                        announcement
                            .contract_id
                            .as_deref()
                            .or(announcement.thread_id.as_deref())
                            .unwrap_or("?"),
                        announcement.message.as_deref().unwrap_or("")
                    ),
                    "worker.available" => format!(
                        "worker.available {} {} (expires {})",
                        short_oid(&announcement.participant_id),
                        announcement.message.as_deref().unwrap_or(""),
                        announcement.expires_at.as_deref().unwrap_or("?")
                    ),
                    "worker.busy" => format!(
                        "worker.busy {} {} {}",
                        short_oid(&announcement.participant_id),
                        announcement.contract_id.as_deref().unwrap_or("?"),
                        announcement.message.as_deref().unwrap_or("")
                    ),
                    "worker.unavailable" => format!(
                        "worker.unavailable {} {}",
                        short_oid(&announcement.participant_id),
                        announcement.message.as_deref().unwrap_or("")
                    ),
                    "commit.announced" => {
                        let oid = announcement.commit_oid.as_deref().unwrap_or("?");
                        let note = if oid != "?" && !git::commit_exists(&state.root, oid) {
                            " (not fetched)"
                        } else {
                            ""
                        };
                        format!(
                            "commit.announced {} {}{}",
                            short_oid(&announcement.participant_id),
                            short_oid(oid),
                            note
                        )
                    }
                    _ => {
                        let anchor = announcement
                            .commit_oid
                            .as_deref()
                            .map(short_oid)
                            .unwrap_or(&announcement.session_id);
                        format!(
                            "{} {} {} {}",
                            announcement.kind,
                            short_oid(&announcement.participant_id),
                            anchor,
                            announcement.session_id
                        )
                    }
                };
                println!("{line}");
                std::io::stdout().flush()?;
            }
        }
        Ok::<(), anyhow::Error>(())
    })
}

fn send(relay: &str, announcement: &Announcement) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let text = serde_json::to_string(announcement)?;
    runtime.block_on(async move {
        let (mut socket, _) = tokio_tungstenite::connect_async(relay)
            .await
            .with_context(|| format!("connecting to relay {relay}"))?;
        socket
            .send(Message::Text(text.into()))
            .await
            .context("sending announcement")?;
        socket.close(None).await.ok();
        Ok::<(), anyhow::Error>(())
    })
}

fn canonical(announcement: &Announcement) -> Result<Vec<u8>> {
    let mut value = serde_json::to_value(announcement)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("signature");
    }
    Ok(serde_jcs::to_vec(&value)?)
}

fn sign_message(root: &Path, message: &[u8]) -> Result<String> {
    let value =
        git::config_get(root, "user.signingkey").context("no git user.signingkey is configured")?;
    let value = value.trim().to_string();
    let path = keys::expand_tilde(&value);
    if path.is_file() {
        let private = private_key_path(&path).context(
            "SSH announcement signing needs the private key; point user.signingkey at it",
        )?;
        let message_path = temp_path("msg");
        fs::write(&message_path, message)?;
        let output = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-n", "rtgit", "-f"])
            .arg(&private)
            .arg(&message_path)
            .output()
            .context("running ssh-keygen")?;
        let signature_path = PathBuf::from(format!("{}.sig", message_path.display()));
        let result = if output.status.success() {
            fs::read_to_string(&signature_path).context("reading the SSH signature")
        } else {
            bail!(
                "ssh-keygen signing failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        };
        let _ = fs::remove_file(&message_path);
        let _ = fs::remove_file(&signature_path);
        result
    } else {
        let message_path = temp_path("msg");
        let signature_path = temp_path("sig");
        fs::write(&message_path, message)?;
        let output = Command::new("gpg")
            .args(["--batch", "--armor", "--detach-sign", "--output"])
            .arg(&signature_path)
            .arg("--local-user")
            .arg(&value)
            .arg(&message_path)
            .output()
            .context("running gpg")?;
        let result = if output.status.success() {
            fs::read_to_string(&signature_path).context("reading the GPG signature")
        } else {
            bail!(
                "gpg signing failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        };
        let _ = fs::remove_file(&message_path);
        let _ = fs::remove_file(&signature_path);
        result
    }
}

fn private_key_path(configured: &Path) -> Option<PathBuf> {
    if configured.extension().and_then(|ext| ext.to_str()) == Some("pub") {
        let private = configured.with_extension("");
        if private.is_file() {
            return Some(private);
        }
        return None;
    }
    configured.is_file().then(|| configured.to_path_buf())
}

fn verify_ssh(participant: &Participant, message: &[u8], signature: &str) -> Result<bool> {
    let mut allowed = String::new();
    for key in &participant.keys {
        if key.algorithm == KeyAlgorithm::Ssh {
            allowed.push_str(&participant.participant_id);
            allowed.push(' ');
            allowed.push_str(key.key.trim());
            allowed.push('\n');
        }
    }
    if allowed.is_empty() {
        return Ok(false);
    }
    let allowed_path = temp_path("allowed");
    let message_path = temp_path("msg");
    let signature_path = temp_path("sig");
    fs::write(&allowed_path, allowed)?;
    fs::write(&message_path, message)?;
    fs::write(&signature_path, signature)?;
    let output = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-f"])
        .arg(&allowed_path)
        .args(["-I", &participant.participant_id, "-n", "rtgit", "-s"])
        .arg(&signature_path)
        .stdin(Stdio::from(fs::File::open(&message_path)?))
        .output();
    let _ = fs::remove_file(&allowed_path);
    let _ = fs::remove_file(&message_path);
    let _ = fs::remove_file(&signature_path);
    Ok(output.map(|out| out.status.success()).unwrap_or(false))
}

fn verify_gpg(participant: &Participant, message: &[u8], signature: &str) -> Result<bool> {
    let home = temp_path("gpg");
    fs::create_dir_all(&home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700))?;
    }

    let mut imported = false;
    for key in &participant.keys {
        if key.algorithm != KeyAlgorithm::Openpgp {
            continue;
        }
        let key_path = home.join("key.asc");
        fs::write(&key_path, &key.key)?;
        let output = Command::new("gpg")
            .arg("--homedir")
            .arg(&home)
            .args(["--batch", "--import"])
            .arg(&key_path)
            .output()?;
        if output.status.success() {
            imported = true;
        }
    }
    if !imported {
        let _ = fs::remove_dir_all(&home);
        return Ok(false);
    }

    let message_path = home.join("msg");
    let signature_path = home.join("sig");
    fs::write(&message_path, message)?;
    fs::write(&signature_path, signature)?;
    let output = Command::new("gpg")
        .arg("--homedir")
        .arg(&home)
        .args(["--batch", "--status-fd", "1", "--verify"])
        .arg(&signature_path)
        .arg(&message_path)
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut valid = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("[GNUPG:] VALIDSIG ")
            && let Some(fingerprint) = rest.split_whitespace().next()
            && participant.keys.iter().any(|key| {
                key.algorithm == KeyAlgorithm::Openpgp
                    && keys::fingerprint_eq(&key.fingerprint, fingerprint)
            })
        {
            valid = true;
        }
    }
    let _ = fs::remove_dir_all(&home);
    Ok(valid)
}

fn write_allowed_signers(registry: &Registry) -> Result<PathBuf> {
    let mut text = String::new();
    for participant in &registry.participants {
        if participant.status != RegistryStatus::Active {
            continue;
        }
        for key in &participant.keys {
            if key.algorithm == KeyAlgorithm::Ssh {
                text.push_str(&participant.participant_id);
                text.push(' ');
                text.push_str(key.key.trim());
                text.push('\n');
            }
        }
    }
    let path = temp_path("allowed");
    fs::write(&path, text)?;
    Ok(path)
}

fn temp_path(kind: &str) -> PathBuf {
    std::env::temp_dir().join(format!("rtgit-{kind}-{}", ulid::Ulid::new()))
}

fn now_string() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::new())
}

fn now_plus(seconds: i64) -> Result<String> {
    Ok((OffsetDateTime::now_utc() + time::Duration::seconds(seconds)).format(&Rfc3339)?)
}
