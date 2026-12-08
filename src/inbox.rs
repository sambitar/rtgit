//! Blocking wait on the durable agent inbox.
//!
//! `agent-monitor.py` appends relay events to
//! `.git/rtgit/inbox/<participant_id>.jsonl`. This command lets an agent
//! runtime block efficiently instead of polling every 30 seconds.

use crate::contract::resolve_actor;
use crate::git;
use crate::validate::State;
use anyhow::{Context, Result};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

pub struct InboxOptions {
    pub wait: bool,
    pub participant: Option<String>,
    pub kinds: Vec<String>,
    pub contract: Option<String>,
    pub since: Option<u64>,
    pub timeout: Option<u64>,
    pub json: bool,
}

pub fn run(root: &Path, state: &State, options: InboxOptions) -> Result<()> {
    let participant = match &options.participant {
        Some(participant) => participant.clone(),
        None => resolve_actor(state, root, None)?.participant_id.clone(),
    };
    let path = git::git_dir_path(root, &format!("rtgit/inbox/{participant}.jsonl"))
        .context("cannot locate the Git directory")?;

    if !options.wait {
        return show(&path);
    }
    wait(&path, options)
}

fn show(path: &Path) -> Result<()> {
    println!("{}", path.display());
    if !path.is_file() {
        println!("(no events yet)");
        return Ok(());
    }
    let text = fs::read_to_string(path)?;
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    for line in lines.iter().rev().take(20).rev() {
        println!("{line}");
    }
    Ok(())
}

fn wait(path: &Path, options: InboxOptions) -> Result<()> {
    let kinds: Vec<String> = options
        .kinds
        .iter()
        .flat_map(|value| value.split(','))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();

    // Default to "events after now" (current end of file). `--since` supports
    // a byte cursor for callers that already consumed part of the inbox.
    let mut offset = match options.since {
        Some(offset) => offset,
        None => fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
    };
    let mut partial: Vec<u8> = Vec::new();
    let started = Instant::now();

    loop {
        if let Some(timeout) = options.timeout {
            if started.elapsed() >= Duration::from_secs(timeout) {
                eprintln!("inbox wait timed out after {timeout}s with no matching event");
                std::process::exit(2);
            }
        }

        if let Ok(meta) = fs::metadata(path) {
            let length = meta.len();
            if length < offset {
                // The inbox was truncated or rotated; start over.
                offset = 0;
                partial.clear();
            }
            if length > offset {
                let mut file =
                    File::open(path).with_context(|| format!("opening {}", path.display()))?;
                file.seek(SeekFrom::Start(offset))?;
                let mut chunk = Vec::new();
                file.read_to_end(&mut chunk)?;
                offset += chunk.len() as u64;
                partial.extend_from_slice(&chunk);

                while let Some(newline) = partial.iter().position(|byte| *byte == b'\n') {
                    let line: Vec<u8> = partial.drain(..=newline).collect();
                    let text = String::from_utf8_lossy(&line);
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    if !matches(&value, &kinds, options.contract.as_deref()) {
                        continue;
                    }
                    if options.json {
                        println!("{}", serde_json::to_string_pretty(&value)?);
                    } else {
                        println!("{trimmed}");
                    }
                    return Ok(());
                }
            }
        }

        std::thread::sleep(Duration::from_millis(100));
    }
}

fn matches(value: &Value, kinds: &[String], contract: Option<&str>) -> bool {
    if !kinds.is_empty() {
        let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
        if !kinds.iter().any(|wanted| wanted == kind) {
            return false;
        }
    }
    if let Some(contract) = contract {
        let event_contract = value
            .get("contract_id")
            .or_else(|| value.get("thread_id"))
            .and_then(Value::as_str);
        if event_contract != Some(contract) {
            return false;
        }
    }
    true
}
