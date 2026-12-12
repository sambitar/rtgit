//! Read-only (plus safe `--fix`) repository diagnostics.

use crate::check;
use crate::git;
use crate::model::ContractStatus;
use crate::session;
use crate::validate::State;
use anyhow::Result;
use serde::Serialize;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub id: String,
    pub severity: Severity,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    pub fixed: bool,
}

#[derive(Debug, Serialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub exit_code: i32,
    pub checks: Vec<Diagnostic>,
}

pub struct DoctorOptions {
    pub json: bool,
    pub offline: bool,
    pub fix: bool,
}

pub fn run(root: &Path, options: DoctorOptions) -> Result<()> {
    let mut checks = Vec::new();
    let git_ok = is_git(root);
    push(
        &mut checks,
        "git-repo",
        if git_ok {
            Severity::Ok
        } else {
            Severity::Error
        },
        if git_ok {
            "Git repository detected"
        } else {
            "not a Git repository"
        },
        None,
    );
    if !git_ok {
        return finish(checks, options.json);
    }

    let rtgit = root.join(".rtgit");
    let has_rtgit = rtgit.join("config.json").is_file();
    push(
        &mut checks,
        "rtgit-present",
        if has_rtgit {
            Severity::Ok
        } else {
            Severity::Error
        },
        if has_rtgit {
            ".rtgit is present"
        } else {
            ".rtgit/config.json is missing"
        },
        Some("run `rtgit init` (or `rtgit setup`) in this repository"),
    );

    let state = if has_rtgit {
        State::load(root).ok()
    } else {
        None
    };

    check_contracts_dir(root, options.fix, &mut checks);
    check_signing(root, &mut checks);
    check_gate_hook(root, &mut checks);
    if let Some(state) = &state {
        check_relay(root, state, options.offline, &mut checks);
        check_registry(root, state, &mut checks);
        check_root_enrollment(root, &mut checks);
        check_contract_expiry(state, &mut checks);
        check_claim_overlaps(state, &mut checks);
    }
    check_origin(root, &mut checks);
    check_stale_refs(root, options.fix, &mut checks);
    check_dirty(root, &mut checks);
    let sessions = state
        .as_ref()
        .map(|state| state.config.sessions.clone())
        .unwrap_or_default();
    check_sessions(root, &sessions, options.fix, &mut checks);

    finish(checks, options.json)
}

fn finish(checks: Vec<Diagnostic>, json: bool) -> Result<()> {
    let errors = checks
        .iter()
        .filter(|check| check.severity == Severity::Error)
        .count();
    let warnings = checks
        .iter()
        .filter(|check| check.severity == Severity::Warning)
        .count();
    let exit_code = if errors > 0 {
        2
    } else if warnings > 0 {
        1
    } else {
        0
    };
    let report = DoctorReport {
        healthy: exit_code == 0,
        exit_code,
        checks,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for check in &report.checks {
            let mark = match check.severity {
                Severity::Ok => "✓",
                Severity::Warning => "!",
                Severity::Error => "✗",
            };
            let fixed = if check.fixed { " (fixed)" } else { "" };
            println!("{mark} {}: {}{fixed}", check.id, check.message);
            if let Some(remediation) = &check.remediation {
                println!("    fix: {remediation}");
            }
        }
        println!("Doctor: {} error(s), {} warning(s)", errors, warnings);
    }
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
    Ok(())
}

fn push(
    checks: &mut Vec<Diagnostic>,
    id: &str,
    severity: Severity,
    message: impl Into<String>,
    remediation: Option<&str>,
) {
    checks.push(Diagnostic {
        id: id.to_string(),
        severity,
        message: message.into(),
        remediation: if severity == Severity::Ok {
            None
        } else {
            remediation.map(str::to_string)
        },
        fixed: false,
    });
}

fn check_contracts_dir(root: &Path, fix: bool, checks: &mut Vec<Diagnostic>) {
    let dir = root.join(".rtgit/contracts");
    if dir.is_dir() {
        push(
            checks,
            "contracts-dir",
            Severity::Ok,
            ".rtgit/contracts exists",
            None,
        );
        return;
    }
    let mut fixed = false;
    if fix && fs::create_dir_all(&dir).is_ok() {
        let keep = dir.join(".gitkeep");
        let _ = fs::write(&keep, "");
        fixed = true;
    }
    let mut diagnostic = Diagnostic {
        id: "contracts-dir".into(),
        severity: if fixed {
            Severity::Ok
        } else {
            Severity::Warning
        },
        message: if fixed {
            "created .rtgit/contracts and .gitkeep".into()
        } else {
            ".rtgit/contracts is missing".into()
        },
        remediation: if fixed {
            None
        } else {
            Some("mkdir -p .rtgit/contracts && touch .rtgit/contracts/.gitkeep".into())
        },
        fixed,
    };
    diagnostic.fixed = fixed;
    checks.push(diagnostic);
}

fn check_signing(root: &Path, checks: &mut Vec<Diagnostic>) {
    let format = git::config_get(root, "gpg.format").unwrap_or_default();
    let key = git::config_get(root, "user.signingkey").unwrap_or_default();
    if format == "ssh" && !key.is_empty() {
        push(
            checks,
            "signing-format",
            Severity::Ok,
            "SSH commit signing is configured",
            None,
        );
    } else {
        push(
            checks,
            "signing-format",
            Severity::Warning,
            format!(
                "SSH commit signing incomplete (gpg.format={:?}, signingkey={:?})",
                format, key
            ),
            Some("git config gpg.format ssh && git config user.signingkey ~/.ssh/id_ed25519.pub"),
        );
    }
}

fn check_gate_hook(root: &Path, checks: &mut Vec<Diagnostic>) {
    let Ok(dir) = crate::gate::git_dir(root) else {
        return;
    };
    for name in ["pre-push", "pre-receive"] {
        let path = dir.join("hooks").join(name);
        if let Ok(text) = fs::read_to_string(&path)
            && text.contains("managed by rtgit")
        {
            push(
                checks,
                "gate-hook",
                Severity::Ok,
                format!("{name} gate hook is installed"),
                None,
            );
            return;
        }
    }
    push(
        checks,
        "gate-hook",
        Severity::Warning,
        "no managed gate hook found",
        Some("rtgit gate install --mode pre-push"),
    );
}

fn check_relay(root: &Path, state: &State, offline: bool, checks: &mut Vec<Diagnostic>) {
    if state.config.relays.is_empty() {
        push(
            checks,
            "relay-config",
            Severity::Warning,
            "no relay configured",
            Some("add a relay to .rtgit/config.json or rerun `rtgit setup --answers`"),
        );
        return;
    }
    push(
        checks,
        "relay-config",
        Severity::Ok,
        format!("relay configured: {}", state.config.relays.join(", ")),
        None,
    );
    if offline {
        push(
            checks,
            "relay-reachable",
            Severity::Ok,
            "relay reachability skipped (--offline)",
            None,
        );
        return;
    }
    let Some(relay) = state.config.relays.first() else {
        return;
    };
    match relay_reachable(relay) {
        Ok(()) => push(
            checks,
            "relay-reachable",
            Severity::Ok,
            format!("relay is reachable: {relay}"),
            None,
        ),
        Err(error) => push(
            checks,
            "relay-reachable",
            Severity::Warning,
            format!("relay is not reachable: {relay} ({error})"),
            Some("start the relay or update .rtgit/config.json"),
        ),
    }
    let _ = root;
}

fn relay_reachable(relay: &str) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(3),
            tokio_tungstenite::connect_async(relay),
        )
        .await
        .map_err(|_| anyhow::anyhow!("timeout"))?
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!(error))
    })
}

fn check_registry(root: &Path, state: &State, checks: &mut Vec<Diagnostic>) {
    let humans: Vec<_> = state
        .registry
        .participants
        .iter()
        .filter(|participant| participant.kind == crate::model::ParticipantType::Human)
        .collect();
    if humans.iter().any(|participant| {
        participant.status == crate::model::RegistryStatus::Active && participant.confirmed
    }) {
        push(
            checks,
            "registry-has-owner",
            Severity::Ok,
            "active confirmed human owner found",
            None,
        );
    } else {
        push(
            checks,
            "registry-has-owner",
            Severity::Error,
            "no active confirmed human owner",
            Some("set a human participant to status active and confirmed:true"),
        );
    }
    let unconfirmed: Vec<_> = state
        .registry
        .participants
        .iter()
        .filter(|participant| {
            participant.status == crate::model::RegistryStatus::Active && !participant.confirmed
        })
        .map(|participant| participant.participant_id.clone())
        .collect();
    if unconfirmed.is_empty() {
        push(
            checks,
            "registry-participants-confirmed",
            Severity::Ok,
            "all active participants are confirmed",
            None,
        );
    } else {
        push(
            checks,
            "registry-participants-confirmed",
            Severity::Warning,
            format!("unconfirmed participants: {}", unconfirmed.join(", ")),
            Some("complete the two-step enrollment acknowledgment with the participant key"),
        );
    }
    let _ = root;
}

fn check_root_enrollment(root: &Path, checks: &mut Vec<Diagnostic>) {
    let Some(root_commit) = root_commit(root) else {
        return;
    };
    let Some(bytes) = git::show(root, &root_commit, ".rtgit/registry.json") else {
        return;
    };
    let Ok(registry) = serde_json::from_slice::<crate::model::Registry>(&bytes) else {
        return;
    };
    let bad = registry
        .participants
        .iter()
        .find(|participant| {
            participant.kind == crate::model::ParticipantType::Human && !participant.confirmed
        })
        .map(|participant| participant.participant_id.clone());
    match bad {
        Some(participant) => push(
            checks,
            "enrollment-root-confirmed",
            Severity::Error,
            format!("root commit enrolls owner {participant} with confirmed:false"),
            Some(
                "set confirmed:true in the root registry commit; two-step enrollment applies \
                 only after a baseline registry exists",
            ),
        ),
        None => push(
            checks,
            "enrollment-root-confirmed",
            Severity::Ok,
            "root enrollment is confirmed:true",
            None,
        ),
    }
}

fn check_contract_expiry(state: &State, checks: &mut Vec<Diagnostic>) {
    let now = time::OffsetDateTime::now_utc();
    let expired = state.contracts.iter().filter(|file| {
        matches!(
            file.contract.status,
            ContractStatus::Accepted | ContractStatus::Active
        ) && file
            .contract
            .expires_at
            .as_deref()
            .and_then(|value| {
                time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .is_some_and(|deadline| deadline <= now)
    });
    let ids: Vec<_> = expired
        .map(|file| file.contract.contract_id.clone())
        .collect();
    if ids.is_empty() {
        push(
            checks,
            "contract-expiry",
            Severity::Ok,
            "no expired active contracts",
            None,
        );
    } else {
        push(
            checks,
            "contract-expiry",
            Severity::Warning,
            format!("expired active contracts: {}", ids.join(", ")),
            Some("transition them to abandoned or create a fresh session contract"),
        );
    }
}

fn check_claim_overlaps(state: &State, checks: &mut Vec<Diagnostic>) {
    match check::run(state) {
        Ok(report) if report.conflicts.is_empty() => push(
            checks,
            "claim-overlaps",
            Severity::Ok,
            "no conflicting active claims",
            None,
        ),
        Ok(report) => push(
            checks,
            "claim-overlaps",
            Severity::Error,
            format!("{} conflicting claim pair(s)", report.conflicts.len()),
            Some("run `rtgit check` and resolve or supersede the contracts"),
        ),
        Err(error) => push(
            checks,
            "claim-overlaps",
            Severity::Warning,
            format!("could not evaluate claims: {error:#}"),
            Some("run `rtgit validate` and `rtgit check`"),
        ),
    }
}

fn check_origin(root: &Path, checks: &mut Vec<Diagnostic>) {
    let Some(origin) = git::config_get(root, "remote.origin.url") else {
        push(
            checks,
            "origin-configured",
            Severity::Warning,
            "no origin remote",
            Some("git remote add origin <url> or use `rtgit init --local-origin <path>`"),
        );
        return;
    };
    push(
        checks,
        "origin-configured",
        Severity::Ok,
        format!("origin: {origin}"),
        None,
    );
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-remote", "origin"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o ConnectTimeout=3 -o BatchMode=yes",
        )
        .output();
    match output {
        Ok(result) if result.status.success() => {
            if String::from_utf8_lossy(&result.stdout).trim().is_empty() {
                push(
                    checks,
                    "origin-empty",
                    Severity::Warning,
                    "origin is reachable but empty",
                    Some("git commit -S and run `rtgit push` to seed it"),
                );
            } else {
                push(
                    checks,
                    "origin-empty",
                    Severity::Ok,
                    "origin advertises refs",
                    None,
                );
            }
            push(
                checks,
                "origin-reachable",
                Severity::Ok,
                "origin is reachable",
                None,
            );
        }
        Ok(result) => push(
            checks,
            "origin-reachable",
            Severity::Error,
            format!(
                "origin is not reachable: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ),
            Some("fix the origin URL or start the local bare origin"),
        ),
        Err(error) => push(
            checks,
            "origin-reachable",
            Severity::Error,
            format!("could not run git ls-remote: {error}"),
            Some("verify Git is installed and the origin is reachable"),
        ),
    }
}

fn check_stale_refs(root: &Path, fix: bool, checks: &mut Vec<Diagnostic>) {
    let Some(origin) = git::config_get(root, "remote.origin.url") else {
        return;
    };
    let refs = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin/",
        ])
        .output();
    let Ok(refs) = refs else {
        return;
    };
    if !refs.status.success() {
        return;
    }
    let mut stale = Vec::new();
    for reference in String::from_utf8_lossy(&refs.stdout).lines() {
        let reference = reference.trim();
        if reference.is_empty() || reference.ends_with("/HEAD") {
            continue;
        }
        let Some(branch) = reference.strip_prefix("refs/remotes/origin/") else {
            continue;
        };
        let remote = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["ls-remote", "origin", &format!("refs/heads/{branch}")])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(
                "GIT_SSH_COMMAND",
                "ssh -o ConnectTimeout=3 -o BatchMode=yes",
            )
            .output();
        let advertised = remote
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .unwrap_or_default();
        if advertised.is_empty() {
            stale.push((reference.to_string(), branch.to_string()));
        }
    }
    let _ = origin;
    if stale.is_empty() {
        push(
            checks,
            "stale-remote-refs",
            Severity::Ok,
            "no stale remote-tracking refs",
            None,
        );
        return;
    }
    let mut fixed_any = false;
    if fix {
        for (reference, _) in &stale {
            if Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["update-ref", "-d", reference])
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
            {
                fixed_any = true;
            }
        }
        let _ = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["update-ref", "-d", "refs/remotes/origin/HEAD"])
            .status();
    }
    let references: Vec<_> = stale
        .iter()
        .map(|(reference, _)| reference.clone())
        .collect();
    checks.push(Diagnostic {
        id: "stale-remote-refs".into(),
        severity: if fixed_any {
            Severity::Ok
        } else {
            Severity::Warning
        },
        message: if fixed_any {
            format!("pruned stale refs: {}", references.join(", "))
        } else {
            format!("stale remote-tracking refs: {}", references.join(", "))
        },
        remediation: if fixed_any {
            None
        } else {
            Some(
                references
                    .iter()
                    .map(|reference| format!("git update-ref -d {reference}"))
                    .collect::<Vec<_>>()
                    .join(" && "),
            )
        },
        fixed: fixed_any,
    });
}

fn check_dirty(root: &Path, checks: &mut Vec<Diagnostic>) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain"])
        .output();
    let dirty: Vec<String> = output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| !line.ends_with(".rtgit/contracts/.gitkeep"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if dirty.is_empty() {
        push(
            checks,
            "dirty-worktree",
            Severity::Ok,
            "working tree is clean",
            None,
        );
    } else {
        push(
            checks,
            "dirty-worktree",
            Severity::Warning,
            format!("working tree has {} change(s)", dirty.len()),
            Some("commit or stash changes before pushing"),
        );
    }
}

fn check_sessions(
    root: &Path,
    sessions: &crate::model::Sessions,
    fix: bool,
    checks: &mut Vec<Diagnostic>,
) {
    let now = time::OffsetDateTime::now_utc();
    let records = session::snapshot(root, &repository_id(root).unwrap_or_default());
    let mut expired = Vec::new();
    for record in &records {
        if session::derive_state(record, sessions, now) == "expired" {
            expired.push(record.session_id.clone());
        }
    }
    if expired.is_empty() {
        push(
            checks,
            "session-expiry",
            Severity::Ok,
            "no expired local sessions",
            None,
        );
        return;
    }
    let mut fixed = false;
    if fix && let Some(dir) = git::git_dir_path(root, "rtgit/sessions") {
        for session_id in &expired {
            if fs::remove_file(dir.join(format!("{session_id}.json"))).is_ok() {
                fixed = true;
            }
        }
    }
    checks.push(Diagnostic {
        id: "session-expiry".into(),
        severity: if fixed {
            Severity::Ok
        } else {
            Severity::Warning
        },
        message: if fixed {
            format!("removed expired sessions: {}", expired.join(", "))
        } else {
            format!("expired local sessions: {}", expired.join(", "))
        },
        remediation: if fixed {
            None
        } else {
            Some("rtgit session stop <id> or rerun doctor with --fix".into())
        },
        fixed,
    });
}

fn is_git(root: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-dir"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn repository_id(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join(".rtgit/config.json")).ok()?;
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()?
        .get("repository_id")?
        .as_str()
        .map(str::to_string)
}

fn root_commit(root: &Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(str::to_string)
}
