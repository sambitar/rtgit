//! Unified activity feed: contracts, transitions, negotiations, and sessions.

use crate::git;
use crate::model::*;
use crate::session;
use crate::validate::State;
use anyhow::Result;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::process::Command;

pub struct FeedOptions {
    pub limit: usize,
    pub since: Option<String>,
    pub json: bool,
}

#[derive(Debug, Serialize)]
struct FeedEntry {
    at: String,
    kind: String,
    participant_id: Option<String>,
    contract_id: Option<String>,
    summary: String,
}

pub fn run(state: &State, options: FeedOptions) -> Result<()> {
    let mut entries = Vec::new();

    for file in &state.contracts {
        let contract = &file.contract;
        let claims = contract
            .scope
            .claims
            .iter()
            .map(|claim| {
                format!(
                    "{}:{}",
                    match claim.mode {
                        ClaimMode::Exclusive => "exclusive",
                        ClaimMode::Shared => "shared",
                        ClaimMode::Observe => "observe",
                    },
                    crate::matching::resource_label(&claim.resource)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        entries.push(FeedEntry {
            at: contract.expires_at.clone().unwrap_or_default(),
            kind: "contract".into(),
            participant_id: Some(contract.created_by.clone()),
            contract_id: Some(contract.contract_id.clone()),
            summary: format!(
                "{} [{}] {} ({} claim(s): {})",
                contract.intent.title,
                contract.status.as_str(),
                contract.intent.objective,
                contract.scope.claims.len(),
                claims
            ),
        });

        // Close-out nudge: evidence exists but the assignee has not completed.
        if contract.status == ContractStatus::Active && !contract.completion.evidence.is_empty() {
            entries.push(FeedEntry {
                at: String::new(),
                kind: "nudge".into(),
                participant_id: contract.assignees.first().cloned(),
                contract_id: Some(contract.contract_id.clone()),
                summary: format!(
                    "evidence is attached; assignee should run `rtgit contract transition {} completed`",
                    contract.contract_id
                ),
            });
        }
    }

    for entry in git_log_entries(&state.root) {
        entries.push(entry);
    }
    for entry in inbox_entries(&state.root) {
        entries.push(entry);
    }
    for record in session::snapshot(&state.root, &state.config.repository_id) {
        entries.push(FeedEntry {
            at: record.last_seen.clone(),
            kind: "session".into(),
            participant_id: Some(record.participant_id.clone()),
            contract_id: None,
            summary: format!(
                "{} {} ({:?})",
                record.session_id,
                if record.closed { "closed" } else { "presence" },
                record.activity
            ),
        });
    }

    entries.retain(|entry| {
        if let Some(since) = &options.since {
            !entry.at.is_empty() && entry.at.as_str() >= since.as_str()
        } else {
            true
        }
    });
    entries.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.kind.cmp(&b.kind)));
    entries.truncate(options.limit);

    if options.json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
    } else if entries.is_empty() {
        println!("(no activity)");
    } else {
        for entry in &entries {
            let at = if entry.at.is_empty() { "-" } else { &entry.at };
            println!(
                "{at}  {:<9}  {:<28}  {}",
                entry.kind,
                entry.contract_id.as_deref().unwrap_or("-"),
                entry.summary
            );
        }
    }
    Ok(())
}

fn git_log_entries(root: &std::path::Path) -> Vec<FeedEntry> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--format=%cI%x09%h%x09%s", "--", ".rtgit/contracts/"])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let at = parts.next()?.to_string();
            let oid = parts.next()?.to_string();
            let subject = parts.next()?.to_string();
            Some(FeedEntry {
                at,
                kind: "transition".into(),
                participant_id: None,
                contract_id: None,
                summary: format!("{oid} {subject}"),
            })
        })
        .collect()
}

fn inbox_entries(root: &std::path::Path) -> Vec<FeedEntry> {
    let Some(dir) = git::git_dir_path(root, "rtgit/inbox") else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines().rev().take(500) {
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let kind = value.get("kind").and_then(Value::as_str).unwrap_or("event");
            if kind != "negotiation.message" && kind != "contract.announced" {
                continue;
            }
            rows.push(FeedEntry {
                at: value
                    .get("sent_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                kind: kind.to_string(),
                participant_id: value
                    .get("participant_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                contract_id: value
                    .get("contract_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                summary: value
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("summary").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    rows
}
