//! `rtgit join`: clone/join a repository and install the local gate.

use crate::gate;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

pub struct JoinOptions {
    pub url: Option<String>,
    pub dir: Option<PathBuf>,
    pub path: Option<PathBuf>,
    pub name: Option<String>,
    pub key: Option<PathBuf>,
    pub relay: Option<String>,
    pub gate: Option<String>,
}

pub fn run(options: JoinOptions) -> Result<()> {
    let root = match options.url {
        Some(url) => {
            let target = options
                .dir
                .unwrap_or_else(|| PathBuf::from(repo_dir_name(&url)));
            if !target.join(".git").exists() {
                let status = Command::new("git")
                    .args(["clone", &url])
                    .arg(&target)
                    .status()
                    .context("running git clone")?;
                if !status.success() {
                    bail!("git clone failed for {url}");
                }
            }
            target.canonicalize().context("resolving clone path")?
        }
        None => match options.path {
            Some(path) => path.canonicalize().context("resolving repository path")?,
            None => std::env::current_dir()?,
        },
    };
    let script = root.join("tools/join-agent.py");
    if !script.is_file() {
        bail!(
            "{} does not contain tools/join-agent.py; this repository was not \
             initialized for open joining",
            root.display()
        );
    }
    let exe = std::env::current_exe().context("locating the rtgit binary")?;
    let mut command = Command::new("python3");
    command
        .arg(&script)
        .arg("--path")
        .arg(&root)
        .env("RTGIT", &exe);
    if let Some(name) = options.name {
        command.args(["--name", &name]);
    }
    if let Some(key) = options.key {
        command.arg("--key").arg(key);
    }
    if let Some(relay) = options.relay {
        command.args(["--relay", &relay]);
    }
    if let Some(gate) = options.gate {
        command.args(["--gate", &gate]);
    }
    let status = command.status().context("running join-agent.py")?;
    if !status.success() {
        bail!("join failed; see the join-agent output above");
    }
    gate::install(&root, gate::InstallMode::PrePush, false)?;
    println!(
        "Joined {}. The pre-push gate is installed; `rtgit push` is the normal path.",
        root.display()
    );
    Ok(())
}

fn repo_dir_name(url: &str) -> String {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("rtgit-clone")
        .trim_end_matches(".git")
        .to_string()
}
