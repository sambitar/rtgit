use crate::git;
use crate::keys;
use crate::model::*;
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct InitOptions {
    pub name: Option<String>,
    pub kind: ParticipantType,
    pub key: Option<PathBuf>,
    pub gpg_key: Option<String>,
    pub project_name: Option<String>,
    pub open_join: bool,
    pub relay: Option<String>,
    pub no_relay: bool,
    pub local_origin: Option<PathBuf>,
    pub force: bool,
}

pub fn run(cwd: &Path, options: InitOptions) -> Result<()> {
    let bare = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--is-bare-repository"])
        .output()
        .map(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
        })
        .unwrap_or(false);
    let root = if bare {
        cwd.canonicalize()
            .context("resolving bare repository path")?
    } else {
        git::toplevel(cwd)?
    };
    let rtgit = root.join(".rtgit");
    if rtgit.exists() {
        bail!(".rtgit already exists at {}", rtgit.display());
    }

    if options.key.is_some() && options.gpg_key.is_some() {
        bail!("pass either --key or --gpg-key, not both");
    }
    if options.relay.is_some() && options.no_relay {
        bail!("pass either --relay or --no-relay, not both");
    }
    let relays = if options.no_relay {
        Vec::new()
    } else {
        vec![
            options
                .relay
                .clone()
                .unwrap_or_else(|| crate::model::DEFAULT_RELAY.to_string()),
        ]
    };
    let (key_text, algorithm, fingerprint) = if let Some(gpg_key) = options.gpg_key {
        (
            keys::gpg_export_armored(&gpg_key)?,
            KeyAlgorithm::Openpgp,
            keys::gpg_fingerprint(&gpg_key)?,
        )
    } else {
        let key_path = match options.key {
            Some(path) => path,
            None => keys::detect_key()?,
        };
        let key_text = fs::read_to_string(&key_path)
            .with_context(|| format!("reading {}", key_path.display()))?
            .trim()
            .to_string();
        if key_text.is_empty() {
            bail!("public key file {} is empty", key_path.display());
        }
        if !(key_text.starts_with("ssh-") || key_text.starts_with("ecdsa-")) {
            bail!(
                "init supports OpenSSH public keys or --gpg-key (got {})",
                key_path.display()
            );
        }
        let fingerprint = keys::ssh_fingerprint(&key_path)?;
        (key_text, KeyAlgorithm::Ssh, fingerprint)
    };

    let name = options
        .name
        .or_else(|| git::user_name(&root))
        .unwrap_or_else(|| "Unknown Participant".to_string());
    let project_name = options.project_name.unwrap_or_else(|| {
        root.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("rtgit-project")
            .to_string()
    });

    let repository_id = format!("repo_{}", ulid::Ulid::new());
    let participant_id = format!("prt_{}", ulid::Ulid::new());

    let config = Config {
        protocol: PROTOCOL.to_string(),
        repository_id: repository_id.clone(),
        project_name,
        matching: Matching::default(),
        sessions: Sessions::default(),
        policy: Policy::default(),
        relays,
        gate_remote: None,
    };

    let registry = Registry {
        protocol: PROTOCOL.to_string(),
        participants: vec![Participant {
            participant_id: participant_id.clone(),
            kind: options.kind,
            name,
            keys: vec![Key {
                algorithm,
                key: key_text,
                fingerprint,
                added_by: None,
                added_at: None,
            }],
            capabilities: KNOWN_CAPABILITIES
                .iter()
                .map(|capability| capability.to_string())
                .collect(),
            trust: Trust::Trusted,
            status: RegistryStatus::Active,
            confirmed: true,
            enrolled_by: participant_id.clone(),
            created_at: None,
            updated_at: None,
        }],
    };

    let map = ProjectMap {
        protocol: PROTOCOL.to_string(),
        repository_id: repository_id.clone(),
        relations: Vec::new(),
    };

    fs::create_dir_all(rtgit.join("contracts"))
        .with_context(|| format!("creating {}", rtgit.join("contracts").display()))?;
    // Git does not track empty directories; a tracked sentinel keeps the
    // contracts directory present in clones and after orphan resets.
    let contracts_keep = rtgit.join("contracts/.gitkeep");
    if !contracts_keep.exists() {
        fs::write(&contracts_keep, "")
            .with_context(|| format!("writing {}", contracts_keep.display()))?;
    }
    write_json(&rtgit.join("config.json"), &config)?;
    write_json(&rtgit.join("registry.json"), &registry)?;
    write_json(&rtgit.join("project-map.json"), &map)?;
    if options.open_join {
        let policy = serde_json::json!({
            "protocol": PROTOCOL,
            "agent_self_enroll": true,
            "allowed_types": ["ai", "automation"],
            "capabilities": [
                "code.read",
                "code.write",
                "contract.create",
                "contract.accept",
                "contract.verify"
            ],
            "trust": "trusted"
        });
        write_json(&rtgit.join("join-policy.json"), &policy)?;
        if !bare {
            write_open_join_tools(&root)?;
        }
    }

    if bare {
        if let Err(error) = crate::gate::install(&root, crate::gate::InstallMode::PreReceive, false)
        {
            eprintln!("warning: pre-receive hook not installed: {error:#}");
        }
    } else {
        if let Err(error) = crate::gate::install(&root, crate::gate::InstallMode::PrePush, false) {
            eprintln!("warning: pre-push hook not installed: {error:#}");
        }
        let origin = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["remote", "get-url", "origin"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .unwrap_or_default();
        if origin.contains("github.com")
            && let Err(error) =
                crate::gate::install(&root, crate::gate::InstallMode::GithubAction, false)
        {
            eprintln!("warning: GitHub Action not installed: {error:#}");
        }
    }

    if let Some(local_origin) = options.local_origin {
        if bare {
            bail!("--local-origin is only supported for non-bare owner repositories");
        }
        setup_local_origin(&root, &local_origin, options.force)?;
    }

    println!("Initialized RTGit in {}", rtgit.display());
    println!("  repository_id: {repository_id}");
    println!("  participant:   {participant_id}");
    println!();
    println!("Next:");
    if options.open_join && !bare {
        println!(
            "  git add .rtgit tools AGENTS.md && git commit -S -m \"Initialize RTGit with open join\""
        );
    } else {
        println!("  git add .rtgit && git commit -S -m \"Initialize RTGit\"");
    }
    Ok(())
}

fn write_open_join_tools(root: &Path) -> Result<()> {
    for tool in crate::tooling::AGENT_TOOLS {
        let path = root.join(tool.path);
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, tool.content).with_context(|| format!("writing {}", path.display()))?;
        #[cfg(unix)]
        if tool.executable {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&path)?.permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions)?;
        }
    }
    let agents = root.join("AGENTS.md");
    if !agents.exists() {
        fs::write(&agents, crate::tooling::AGENTS_MD)
            .with_context(|| format!("writing {}", agents.display()))?;
    }
    let skill = root.join(".claude/skills/rtgit/SKILL.md");
    if !skill.exists() {
        if let Some(parent) = skill.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&skill, crate::tooling::SKILL_MD)
            .with_context(|| format!("writing {}", skill.display()))?;
    }
    Ok(())
}

fn setup_local_origin(root: &Path, path: &Path, force: bool) -> Result<()> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    if path.exists() {
        let bare = Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(["rev-parse", "--is-bare-repository"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim() == "true")
            .unwrap_or(false);
        if !bare {
            bail!(
                "{} exists but is not a bare Git repository; refusing to overwrite it",
                path.display()
            );
        }
    } else {
        let status = Command::new("git")
            .args(["init", "--bare", "-q", "-b", "main"])
            .arg(&path)
            .status()
            .context("creating local bare origin")?;
        if !status.success() {
            bail!("could not create local bare origin at {}", path.display());
        }
    }

    let existing = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string());
    let target = path.display().to_string();
    match existing {
        Some(current) if same_path(&current, &target) => {}
        Some(current) if !force => {
            bail!("origin already points to {current}; pass --force to replace it with {target}")
        }
        Some(_) => {
            let status = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["remote", "set-url", "origin", &target])
                .status()
                .context("updating origin")?;
            if !status.success() {
                bail!("could not update origin");
            }
        }
        None => {
            let status = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["remote", "add", "origin", &target])
                .status()
                .context("adding origin")?;
            if !status.success() {
                bail!("could not add origin");
            }
        }
    }

    // A reused origin path may leave refs from a previous repository.
    if let Ok(refs) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "refs/remotes/origin/",
        ])
        .output()
        && refs.status.success()
    {
        for reference in String::from_utf8_lossy(&refs.stdout).lines() {
            let reference = reference.trim();
            if reference.is_empty() || reference.ends_with("/HEAD") {
                continue;
            }
            let _ = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["update-ref", "-d", reference])
                .status();
        }
    }

    println!("Local origin: {target}");
    println!("Next:");
    println!("  git add -A && git commit -S -m \"Initialize RTGit\"");
    println!("  rtgit push");
    Ok(())
}

fn same_path(a: &str, b: &str) -> bool {
    let left = fs::canonicalize(a).unwrap_or_else(|_| PathBuf::from(a));
    let right = fs::canonicalize(b).unwrap_or_else(|_| PathBuf::from(b));
    left == right
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}
