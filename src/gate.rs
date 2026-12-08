//! Built-in claim gate: validates pushed commit ranges without a Python script.

use crate::audit;
use crate::git;
use crate::matching;
use crate::model::*;
use crate::validate::State;
use anyhow::{Context, Result, bail};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub enum CheckMode {
    PreReceive,
    PrePush,
    Range { base: Option<String>, head: String },
}

pub fn check(root: &Path, mode: CheckMode) -> Result<()> {
    let mut violations = Vec::new();
    let mut checked = 0usize;
    match mode {
        CheckMode::Range { base, head } => {
            checked += validate_range(root, base.as_deref(), &head, &mut violations)?;
        }
        CheckMode::PreReceive => {
            for (old, new, reference) in read_pre_receive() {
                if new.chars().all(|c| c == '0') {
                    violations.push(format!("refusing deletion of {reference}"));
                    continue;
                }
                let base = if old.chars().all(|c| c == '0') {
                    None
                } else {
                    Some(old.as_str())
                };
                checked += validate_range(root, base, &new, &mut violations)?;
            }
        }
        CheckMode::PrePush => {
            for (_local_ref, local_sha, _remote_ref, remote_sha) in read_pre_push() {
                if local_sha.chars().all(|c| c == '0') {
                    continue;
                }
                let base = if remote_sha.chars().all(|c| c == '0') {
                    None
                } else {
                    Some(remote_sha.as_str())
                };
                checked += validate_range(root, base, &local_sha, &mut violations)?;
            }
        }
    }
    if violations.is_empty() {
        println!("rtgit gate: OK ({checked} commit(s))");
        Ok(())
    } else {
        eprintln!("rtgit gate: {} violation(s)", violations.len());
        for violation in &violations {
            eprintln!("  - {violation}");
        }
        std::process::exit(1);
    }
}

/// Validate without exiting; used by gate check, push, and tests.
pub fn validate_range(
    root: &Path,
    base: Option<&str>,
    head: &str,
    violations: &mut Vec<String>,
) -> Result<usize> {
    let state =
        State::load_at(root, head).with_context(|| format!("loading .rtgit state at {head}"))?;
    let allowed = audit::write_allowed_signers(&state.registry)?;
    let result = validate_with_allowed(root, base, head, &state, &allowed, violations);
    let _ = fs::remove_file(&allowed);
    result
}

fn validate_with_allowed(
    root: &Path,
    base: Option<&str>,
    head: &str,
    state: &State,
    allowed: &Path,
    violations: &mut Vec<String>,
) -> Result<usize> {
    let report = audit::run_range(root, base, head)?;
    for violation in report.violations {
        let rule = violation
            .rule
            .as_deref()
            .map(|rule| format!("[{rule}] "))
            .unwrap_or_default();
        match violation.file {
            Some(file) => violations.push(format!(
                "{} {file}: {rule}{}",
                short(&violation.commit),
                violation.message
            )),
            None => violations.push(format!(
                "{}: {rule}{}",
                short(&violation.commit),
                violation.message
            )),
        }
    }

    let range = match base {
        Some(base) if !base.is_empty() => format!("{base}..{head}"),
        _ => head.to_string(),
    };
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-list", "--no-merges", &range])
        .output()
        .context("running git rev-list for gate")?;
    if !output.status.success() {
        bail!(
            "bad revision range {range}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let commits: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    let case_sensitive = state.config.matching.case_sensitive;

    for commit in &commits {
        let info = git::signature_info(root, commit, allowed);
        let Some((status, principal, fingerprint)) = info else {
            violations.push(format!(
                "[identity.signature] {}: cannot inspect signature",
                short(commit)
            ));
            continue;
        };
        if status != 'G' {
            violations.push(format!(
                "[identity.signature] {}: commit is not signed by a verifiable enrolled key ({status})",
                short(commit)
            ));
            continue;
        }
        let actor = state.registry.participants.iter().find(|participant| {
            participant.participant_id == principal
                || participant
                    .keys
                    .iter()
                    .any(|key| crate::keys::fingerprint_eq(&key.fingerprint, &fingerprint))
        });
        let Some(actor) = actor else {
            violations.push(format!(
                "[identity.enrolled] {}: signer is not enrolled in the registry at {head}",
                short(commit)
            ));
            continue;
        };
        if actor.status != RegistryStatus::Active || !actor.confirmed {
            violations.push(format!(
                "[identity.confirmed] {}: signer {} is not active and confirmed",
                short(commit),
                actor.participant_id
            ));
            continue;
        }
        if actor.kind == ParticipantType::Human {
            // Governance root; audit still checks .rtgit transition rules.
            continue;
        }
        for path in git::changed_paths(root, commit) {
            if path == ".rtgit/registry.json" {
                // Audit validates the exact enrollment acknowledgment/self-enroll.
                continue;
            }
            if path.starts_with(".rtgit/contracts/") {
                check_contract_change(root, commit, &path, actor, &state.config, violations);
                continue;
            }
            if path.starts_with(".rtgit/") {
                violations.push(format!(
                    "[claims.rtgit] {} {path}: agents may not change .rtgit except enrollment \
                     acknowledgment and proposed contracts",
                    short(commit)
                ));
                continue;
            }
            if !claim_covered(
                &state.contracts,
                &actor.participant_id,
                &path,
                case_sensitive,
            ) {
                violations.push(format!(
                    "[claims.path] {} {path}: no active exclusive/shared claim for {}",
                    short(commit),
                    actor.participant_id
                ));
            }
        }
    }
    Ok(commits.len())
}

fn check_contract_change(
    root: &Path,
    commit: &str,
    path: &str,
    actor: &Participant,
    config: &Config,
    violations: &mut Vec<String>,
) {
    let new = contract_at(root, commit, path);
    let old = contract_at(root, &format!("{commit}^"), path);
    let Some(new) = new else {
        violations.push(format!(
            "[contract.parse] {} {path}: contract cannot be parsed",
            short(commit)
        ));
        return;
    };

    if actor.kind == ParticipantType::Human {
        return;
    }

    let changed_status = old
        .as_ref()
        .map(|old| old.status != new.status)
        .unwrap_or(true);
    if changed_status
        && matches!(
            new.status,
            ContractStatus::Accepted | ContractStatus::Active
        )
    {
        if !session_scoped(&new) {
            violations.push(format!(
                "[contract.standing] {} {path}: standing contracts may only be activated by a human",
                short(commit)
            ));
        } else if contract_expired(&new) {
            violations.push(format!(
                "[contract.session-expired] {} {path}: session contract has expired",
                short(commit)
            ));
        }
    }

    if new.status == ContractStatus::Completed
        && (config.policy.require_test_evidence || new.constraints.require_test_evidence)
        && !new.completion.evidence.iter().any(|evidence| {
            matches!(
                evidence,
                Evidence::Check {
                    result: CheckResult::Pass,
                    ..
                }
            )
        })
    {
        violations.push(format!(
            "[evidence.test-required] {} {path}: completion requires a passing test/check evidence entry",
            short(commit)
        ));
    }
}

fn contract_at(root: &Path, revision: &str, path: &str) -> Option<Contract> {
    git::show(root, revision, path).and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn session_scoped(contract: &Contract) -> bool {
    contract.session_id.is_some() && contract.expires_at.is_some()
}

fn contract_expired(contract: &Contract) -> bool {
    let Some(expires_at) = &contract.expires_at else {
        return false;
    };
    time::OffsetDateTime::parse(expires_at, &time::format_description::well_known::Rfc3339)
        .map(|deadline| deadline <= time::OffsetDateTime::now_utc())
        .unwrap_or(false)
}

fn claim_covered(
    contracts: &[crate::validate::ContractFile],
    participant_id: &str,
    path: &str,
    case_sensitive: bool,
) -> bool {
    contracts.iter().any(|file| {
        let contract = &file.contract;
        contract.status == ContractStatus::Active
            && contract.assignees.iter().any(|id| id == participant_id)
            && contract.scope.claims.iter().any(|claim| {
                claim.mode != ClaimMode::Observe
                    && matching::resources_overlap(
                        &claim.resource,
                        &Resource::File {
                            path: path.to_string(),
                        },
                        case_sensitive,
                    ) == Some(true)
            })
    })
}

fn short(oid: &str) -> &str {
    &oid[..oid.len().min(12)]
}

fn read_pre_receive() -> Vec<(String, String, String)> {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    input
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some((
                parts.next()?.to_string(),
                parts.next()?.to_string(),
                parts.next()?.to_string(),
            ))
        })
        .collect()
}

fn read_pre_push() -> Vec<(String, String, String, String)> {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    input
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some((
                parts.next()?.to_string(),
                parts.next()?.to_string(),
                parts.next()?.to_string(),
                parts.next()?.to_string(),
            ))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    PreReceive,
    PrePush,
    GithubAction,
}

pub fn install(root: &Path, mode: InstallMode, force: bool) -> Result<()> {
    match mode {
        InstallMode::GithubAction => install_action(root, force),
        InstallMode::PreReceive | InstallMode::PrePush => install_hook(root, mode, force),
    }
}

fn install_hook(root: &Path, mode: InstallMode, force: bool) -> Result<()> {
    let git_dir = git_dir(root)?;
    let hooks = git_dir.join("hooks");
    fs::create_dir_all(&hooks).with_context(|| format!("creating {}", hooks.display()))?;
    let name = match mode {
        InstallMode::PreReceive => "pre-receive",
        InstallMode::PrePush => "pre-push",
        InstallMode::GithubAction => unreachable!(),
    };
    let path = hooks.join(name);
    let marker = "# managed by rtgit gate install";
    let exe = std::env::current_exe().context("locating the rtgit binary")?;
    let flag = match mode {
        InstallMode::PreReceive => "--pre-receive",
        InstallMode::PrePush => "--pre-push",
        InstallMode::GithubAction => unreachable!(),
    };
    let content = format!(
        "#!/bin/sh\n{marker}\nexec \"{}\" gate check {flag}\n",
        exe.display()
    );
    write_managed(&path, &content, marker, force)?;
    make_executable(&path)?;
    println!("Installed {} hook at {}", name, path.display());
    Ok(())
}

fn install_action(root: &Path, force: bool) -> Result<()> {
    let path = root.join(".github/workflows/rtgit-gate.yml");
    let marker = "# managed by rtgit gate install";
    let content = format!(
        r#"{marker}
name: RTGit gate
on:
  push:
  pull_request:
jobs:
  gate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - name: Install rtgit
        run: cargo install --git https://github.com/sambitar/rtgit --locked
      - name: Gate
        shell: bash
        run: |
          if [ "${{{{ github.event_name }}}}" = "pull_request" ]; then
            rtgit gate check --range "${{{{ github.event.pull_request.base.sha }}}}..${{{{ github.event.pull_request.head.sha }}}}"
          else
            rtgit gate check --range "${{{{ github.event.before }}}}..${{{{ github.sha }}}}"
          fi
"#
    );
    write_managed(&path, &content, marker, force)?;
    println!("Installed GitHub gate workflow at {}", path.display());
    Ok(())
}

fn write_managed(path: &Path, content: &str, marker: &str, force: bool) -> Result<()> {
    if path.exists() {
        let existing = fs::read_to_string(path).unwrap_or_default();
        if !existing.contains(marker) {
            if !force {
                bail!(
                    "{} already exists and is not managed by rtgit; rerun with --force \
                     (the existing file will be backed up)",
                    path.display()
                );
            }
            let backup = path.with_extension("rtgit-backup");
            fs::copy(path, &backup).with_context(|| format!("backing up {}", path.display()))?;
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

pub fn git_dir(root: &Path) -> Result<PathBuf> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-dir"])
        .output()
        .context("running git rev-parse --git-dir")?;
    if !output.status.success() {
        bail!(
            "not a Git repository: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let raw = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    Ok(if raw.is_absolute() {
        raw
    } else {
        root.join(raw)
    })
}
