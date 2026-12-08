use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn detect_key() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")?;
    for name in ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"] {
        let candidate = home.join(".ssh").join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    bail!("no SSH public key found; pass --key <path> or create ~/.ssh/id_ed25519.pub")
}

pub fn ssh_fingerprint(path: &Path) -> Result<String> {
    let output = Command::new("ssh-keygen")
        .arg("-lf")
        .arg(path)
        .output()
        .context("running ssh-keygen")?;
    if !output.status.success() {
        bail!("ssh-keygen could not read {}", path.display());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for token in text.split_whitespace() {
        if token.starts_with("SHA256:") || token.starts_with("MD5:") {
            return Ok(token.to_string());
        }
    }
    bail!(
        "could not find a fingerprint in ssh-keygen output for {}",
        path.display()
    )
}

pub fn gpg_fingerprint(key_id: &str) -> Result<String> {
    let output = Command::new("gpg")
        .args(["--with-colons", "--fingerprint", key_id])
        .output()
        .context("running gpg")?;
    if !output.status.success() {
        bail!("gpg could not resolve key {key_id}");
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.first() == Some(&"fpr") && fields.len() > 9 && !fields[9].is_empty() {
            return Ok(fields[9].to_ascii_uppercase());
        }
    }
    bail!("no fingerprint found for gpg key {key_id}")
}

pub fn gpg_export_armored(key_id: &str) -> Result<String> {
    let output = Command::new("gpg")
        .args(["--armor", "--export", key_id])
        .output()
        .context("running gpg")?;
    if !output.status.success() {
        bail!("gpg could not export key {key_id}");
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        bail!("gpg exported no public key for {key_id}");
    }
    Ok(text)
}

/// Resolve the fingerprint of a configured Git signing key: a path to an
/// OpenSSH key file, or a GPG key id / fingerprint.
pub fn signing_fingerprint(value: &str) -> Result<String> {
    if value.starts_with("key::") || value.starts_with("ssh-") {
        bail!("inline signing keys are not supported; configure a key path or a gpg key id");
    }
    let path = expand_tilde(value);
    if path.is_file() {
        ssh_fingerprint(&path)
    } else {
        gpg_fingerprint(value)
    }
}

pub fn fingerprint_eq(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.starts_with("SHA256:") || b.starts_with("SHA256:") {
        return false;
    }
    let normalize = |value: &str| -> String {
        value
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .flat_map(|c| c.to_uppercase())
            .collect()
    };
    normalize(a) == normalize(b)
}

pub fn expand_tilde(value: &str) -> PathBuf {
    if let Some(rest) = value.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(value)
}
