use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn toplevel(path: &Path) -> Result<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .with_context(|| format!("running git in {}", path.display()))?;
    if !out.status.success() {
        bail!("{} is not inside a git repository", path.display());
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        bail!(
            "git did not report a repository root for {}",
            path.display()
        );
    }
    Ok(PathBuf::from(text))
}

pub fn show(root: &Path, rev: &str, relpath: &str) -> Option<Vec<u8>> {
    let spec = format!("{rev}:{relpath}");
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("show")
        .arg(&spec)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn tree_paths(root: &Path) -> Vec<String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-tree", "-r", "--name-only", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn last_commit_for_path(root: &Path, relpath: &str) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "-1", "--format=%H", "--", relpath])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn is_ancestor(root: &Path, commit: &str, descendant: &str) -> Option<bool> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["merge-base", "--is-ancestor", commit, descendant])
        .output()
        .ok()?;
    match out.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

pub fn user_name(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "user.name"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!name.is_empty()).then_some(name)
}

pub fn config_get(root: &Path, key: &str) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

pub fn head_oid(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!oid.is_empty()).then_some(oid)
}

pub fn is_clean_path(root: &Path, relpath: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--", relpath])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| out.stdout.is_empty())
        .unwrap_or(false)
}

pub fn current_branch(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!branch.is_empty()).then_some(branch)
}

pub fn commit_exists(root: &Path, oid: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "-e", &format!("{oid}^{{commit}}")])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

pub fn git_dir_path(root: &Path, relative: &str) -> Option<PathBuf> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-path", relative])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return None;
    }
    let path = PathBuf::from(path);
    Some(if path.is_absolute() {
        path
    } else {
        root.join(path)
    })
}

pub fn rev_list_first_parent(root: &Path) -> Vec<String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "rev-list",
            "--first-parent",
            "--no-merges",
            "--reverse",
            "HEAD",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn changed_paths(root: &Path, commit: &str) -> Vec<String> {
    let parent = format!("{commit}^");
    let diff = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--name-only", &parent, commit])
        .output()
        .ok()
        .filter(|out| out.status.success());
    if let Some(out) = diff {
        return String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect();
    }
    // Root commit: every path in the tree.
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-tree", "-r", "--name-only", commit])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Returns (signature status char, signer principal, signing key fingerprint).
pub fn signature_info(
    root: &Path,
    commit: &str,
    allowed_signers: &Path,
) -> Option<(char, String, String)> {
    let config = format!("gpg.ssh.allowedSignersFile={}", allowed_signers.display());
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("-c")
        .arg(config)
        .args(["log", "-1", "--format=%G?%x00%GS%x00%GF", commit])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("");
    let mut parts = line.split('\0');
    let status = parts.next().and_then(|s| s.chars().next()).unwrap_or('N');
    let principal = parts.next().unwrap_or("").to_string();
    let fingerprint = parts.next().unwrap_or("").to_string();
    Some((status, principal, fingerprint))
}
