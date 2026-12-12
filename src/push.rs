//! `rtgit push`: validate, fetch, rebase with re-signing, retry, verify.

use crate::gate;
use crate::git;
use crate::validate::State;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub struct PushOptions {
    pub remote: Option<String>,
    pub branch: Option<String>,
    pub dry_run: bool,
    pub no_rebase: bool,
}

pub fn run(root: &Path, options: PushOptions) -> Result<()> {
    let state = State::load(root).ok();
    let remote = resolve_remote(root, state.as_ref(), options.remote.as_deref())?;
    let branch = match options.branch {
        Some(branch) => branch,
        None => git::current_branch(root).context("cannot determine the current branch")?,
    };
    if branch == "HEAD" {
        bail!("detached HEAD; check out a branch before pushing");
    }
    let head = git::head_oid(root).context("reading HEAD")?;

    // Local validation before touching the network, using the last known
    // remote-tracking tip when available.
    let mut base = remote_tip(root, &remote, &branch);
    validate(root, base.as_deref(), &head)?;

    fetch(root, &remote)?;
    let tracking = remote_tip(root, &remote, &branch);
    let advertised = advertised_tip(root, &remote, &branch)?;
    if tracking.is_some() && advertised.is_none() {
        let reference = format!("refs/remotes/{remote}/{branch}");
        bail!(
            "stale remote-tracking ref {reference}: {remote} does not advertise \
             refs/heads/{branch}. Refusing to rebase onto it.\n\
             Fix:\n  git update-ref -d {reference}\n  git update-ref -d refs/remotes/{remote}/HEAD\n  \
             git fetch {remote}"
        );
    }
    if let (Some(tracking), Some(advertised)) = (&tracking, &advertised)
        && tracking != advertised
    {
        bail!(
            "remote-tracking ref refs/remotes/{remote}/{branch} is {tracking}, but \
             {remote} advertises {advertised}. Run `git fetch {remote}` and retry."
        );
    }
    let fetched = advertised.or(tracking);
    if fetched != base {
        base = fetched;
        validate(root, base.as_deref(), &head)?;
    }

    let needs_rebase = base
        .as_ref()
        .is_some_and(|tip| git::is_ancestor(root, tip, &head) != Some(true));
    if options.dry_run {
        println!(
            "Dry run: would push {branch} to {remote}{}",
            if needs_rebase {
                " after rebasing/re-signing onto the remote tip"
            } else {
                ""
            }
        );
        return Ok(());
    }
    if needs_rebase {
        let tip = base.as_ref().expect("needs_rebase implies a remote tip");
        if options.no_rebase {
            bail!(
                "push rejected: {remote}/{branch} has commits not in HEAD and --no-rebase was set"
            );
        }
        rebase(root, &remote, &branch)?;
        let new_head = git::head_oid(root).context("reading HEAD after rebase")?;
        validate(root, Some(tip.as_str()), &new_head)?;
    }

    for attempt in 0..3 {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["push", &remote, &format!("HEAD:refs/heads/{branch}")])
            .output()
            .context("running git push")?;
        if output.status.success() {
            let head = git::head_oid(root).context("reading HEAD")?;
            let remote_oid = remote_tip(root, &remote, &branch)
                .context("cannot read the remote branch after push")?;
            if remote_oid != head {
                bail!(
                    "push reported success but {remote}/{branch} is {remote_oid}, expected {head}"
                );
            }
            println!("Pushed {branch} to {remote} ({})", short(&head));
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if attempt == 2 || options.no_rebase {
            bail!("push failed after {attempt} retry attempt(s):\n{stderr}");
        }
        eprintln!(
            "push raced another writer; fetching and rebasing before retry {}/2",
            attempt + 1
        );
        fetch(root, &remote)?;
        let Some(tip) = remote_tip(root, &remote, &branch) else {
            bail!("remote branch disappeared during push retry:\n{stderr}");
        };
        if git::is_ancestor(root, &tip, "HEAD") == Some(true) {
            bail!("push failed but HEAD already contains {remote}/{branch}:\n{stderr}");
        }
        rebase(root, &remote, &branch)?;
        let head = git::head_oid(root).context("reading HEAD after retry rebase")?;
        validate(root, Some(tip.as_str()), &head)?;
    }
    unreachable!()
}

fn resolve_remote(root: &Path, state: Option<&State>, explicit: Option<&str>) -> Result<String> {
    let candidates: Vec<String> = [
        explicit.map(str::to_string),
        state.and_then(|state| state.config.gate_remote.clone()),
        Some("origin".to_string()),
        Some("gate".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    for candidate in candidates {
        if remote_exists(root, &candidate) {
            return Ok(candidate);
        }
    }
    bail!("no gate remote found; add `origin` or set gate_remote in .rtgit/config.json")
}

fn remote_exists(root: &Path, remote: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["remote", "get-url", remote])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn remote_tip(root: &Path, remote: &str, branch: &str) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/{remote}/{branch}"),
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!oid.is_empty()).then_some(oid)
}

fn advertised_tip(root: &Path, remote: &str, branch: &str) -> Result<Option<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-remote", remote, &format!("refs/heads/{branch}")])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o ConnectTimeout=3 -o BatchMode=yes",
        )
        .output()
        .context("running git ls-remote")?;
    if !output.status.success() {
        bail!(
            "git ls-remote {remote} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text
        .split_whitespace()
        .next()
        .filter(|oid| !oid.is_empty())
        .map(str::to_string))
}

fn fetch(root: &Path, remote: &str) -> Result<()> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["fetch", remote])
        .output()
        .context("running git fetch")?;
    if !output.status.success() {
        bail!(
            "git fetch {remote} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

fn validate(root: &Path, base: Option<&str>, head: &str) -> Result<()> {
    let mut violations = Vec::new();
    gate::validate_range(root, base, head, &mut violations)?;
    if violations.is_empty() {
        return Ok(());
    }
    eprintln!("rtgit gate: {} violation(s)", violations.len());
    for violation in &violations {
        eprintln!("  - {violation}");
    }
    bail!("local gate validation failed; fix the violations before pushing")
}

fn rebase(root: &Path, remote: &str, branch: &str) -> Result<()> {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--untracked-files=no"])
        .output()
        .context("checking working tree")?;
    if !String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        bail!("working tree has uncommitted changes; commit or stash before rebasing");
    }
    let upstream = format!("{remote}/{branch}");
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rebase", "--gpg-sign", &upstream])
        .output()
        .context("running git rebase")?;
    if !output.status.success() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rebase", "--abort"])
            .output();
        bail!(
            "rebase onto {upstream} conflicted; aborted cleanly.\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    println!("Rebased and re-signed local commits onto {upstream}");
    Ok(())
}

fn short(oid: &str) -> &str {
    &oid[..oid.len().min(12)]
}
