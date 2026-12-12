//! Context-aware setup planner and executor.

use crate::gate;
use crate::init;
use crate::join;
use crate::model::{DEFAULT_RELAY, ParticipantType};
use crate::push;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const MODES: &[&str] = &[
    "owner_new",
    "owner_existing",
    "agent_join",
    "agent_current",
    "repair",
];

#[derive(Debug, Serialize)]
pub struct SetupContext {
    pub path: String,
    pub is_git: bool,
    pub bare: bool,
    pub has_rtgit: bool,
    pub origin: Option<String>,
    pub signing_key: Option<String>,
    pub relays: Vec<String>,
    pub relay_policy_mode: Option<String>,
    pub gate_hook: bool,
    pub skill_installed: bool,
    pub dirty: bool,
    pub suggested_mode: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupQuestion {
    pub id: String,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Answers {
    pub mode: Option<String>,
    pub name: Option<String>,
    pub participant_type: Option<String>,
    pub key: Option<String>,
    /// "remote" (cloud wss:// relay) or "local" (loopback ws://127.0.0.1 relay)
    pub collab_mode: Option<String>,
    pub relay: Option<String>,
    pub open_join: Option<bool>,
    pub install_skill: Option<bool>,
    pub commit: Option<bool>,
    pub push: Option<bool>,
    pub repo_url: Option<String>,
    pub dir: Option<String>,
}

#[derive(Debug, Serialize)]
struct Plan {
    context: SetupContext,
    mode: String,
    questions: Vec<SetupQuestion>,
    actions: Vec<String>,
    warnings: Vec<String>,
    answers: Answers,
}

pub struct SetupOptions {
    pub plan: bool,
    pub answers: Option<PathBuf>,
    pub yes: bool,
    pub mode: Option<String>,
    pub url: Option<String>,
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    pub key: Option<PathBuf>,
    pub relay: Option<String>,
    pub no_relay: bool,
    pub no_commit: bool,
    pub no_push: bool,
    pub no_open_join: bool,
}

pub fn run(root: &Path, options: SetupOptions) -> Result<()> {
    let context = detect(root)?;
    let mut answers = load_answers(options.answers.as_deref())?;
    apply_cli_overrides(&mut answers, &options);
    if answers.mode.is_none() && answers.repo_url.is_some() {
        answers.mode = Some("agent_join".to_string());
    }

    if options.plan {
        let mode = resolve_mode(&answers, &context)?;
        print_plan(&context, &mode, &answers, Vec::new())?;
        return Ok(());
    }

    let interactive = io::stdin().is_terminal()
        && !options.yes
        && options.mode.is_none()
        && options.answers.is_none();
    if interactive {
        prompt_mode(&context, &mut answers)?;
        prompt_details(&context, &mut answers)?;
    } else if options.mode.is_none() && options.answers.is_none() && !options.yes {
        bail!(
            "non-interactive setup: use `--plan --json`, `--answers <file>`, \
             or `--yes` with `--mode`"
        );
    }

    let mode = resolve_mode(&answers, &context)?;
    let actions = plan_actions(&context, &mode, &answers);
    print_plan(&context, &mode, &answers, actions.clone())?;

    if interactive {
        let confirmed = prompt_bool("Apply this plan?", true)?;
        if !confirmed {
            println!("Setup cancelled.");
            return Ok(());
        }
    }

    execute(root, &context, &mode, &answers)?;
    println!("Setup complete.");
    Ok(())
}

fn detect(root: &Path) -> Result<SetupContext> {
    let git = |args: &[&str]| -> Option<String> {
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let is_git = git(&["rev-parse", "--git-dir"]).is_some();
    let bare = git(&["rev-parse", "--is-bare-repository"]).as_deref() == Some("true");
    let has_rtgit = root.join(".rtgit").is_dir();
    let origin = git(&["remote", "get-url", "origin"]).filter(|value| !value.is_empty());
    let signing_key = git(&["config", "user.signingkey"]).filter(|value| !value.is_empty());
    let relays = read_relays(root, has_rtgit);
    let relay_policy_mode = read_relay_policy_mode(root, has_rtgit);
    let skill_installed = root.join(".claude/skills/rtgit/SKILL.md").is_file();
    let dirty = git(&["status", "--porcelain"])
        .map(|value| !value.is_empty())
        .unwrap_or(false);
    let gate_hook = if is_git {
        gate::git_dir(root)
            .ok()
            .map(|dir| {
                (dir.join("hooks/pre-push").is_file() || dir.join("hooks/pre-receive").is_file())
                    && fs::read_to_string(dir.join("hooks/pre-push"))
                        .or_else(|_| fs::read_to_string(dir.join("hooks/pre-receive")))
                        .map(|text| text.contains("managed by rtgit"))
                        .unwrap_or(false)
            })
            .unwrap_or(false)
    } else {
        false
    };
    let suggested_mode = if !is_git {
        if origin.is_some() {
            "agent_join".to_string()
        } else {
            "owner_new".to_string()
        }
    } else if !has_rtgit {
        "owner_new".to_string()
    } else if relays.is_empty() || !gate_hook {
        "repair".to_string()
    } else {
        "agent_current".to_string()
    };
    Ok(SetupContext {
        path: root.display().to_string(),
        is_git,
        bare,
        has_rtgit,
        origin,
        signing_key,
        relays,
        relay_policy_mode,
        gate_hook,
        skill_installed,
        dirty,
        suggested_mode,
    })
}

fn read_relay_policy_mode(root: &Path, has_rtgit: bool) -> Option<String> {
    if !has_rtgit {
        return None;
    }
    fs::read_to_string(root.join(".rtgit/config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("relay_policy")
                .and_then(|policy| policy.get("mode"))
                .and_then(|mode| mode.as_str())
                .map(str::to_string)
        })
}

fn read_relays(root: &Path, has_rtgit: bool) -> Vec<String> {
    if !has_rtgit {
        return Vec::new();
    }
    fs::read_to_string(root.join(".rtgit/config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("relays")
                .and_then(|relays| relays.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            item.as_str()
                                .or_else(|| item.get("url").and_then(|url| url.as_str()))
                                .map(str::to_string)
                        })
                        .collect()
                })
        })
        .unwrap_or_default()
}

fn load_answers(path: Option<&Path>) -> Result<Answers> {
    let Some(path) = path else {
        return Ok(Answers::default());
    };
    let text =
        fs::read_to_string(path).with_context(|| format!("reading answers {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing answers {}", path.display()))
}

fn apply_cli_overrides(answers: &mut Answers, options: &SetupOptions) {
    if let Some(mode) = &options.mode {
        answers.mode = Some(mode.clone());
    }
    if let Some(url) = &options.url {
        answers.repo_url = Some(url.clone());
    }
    if let Some(dir) = &options.dir {
        answers.dir = Some(dir.display().to_string());
    }
    if let Some(name) = &options.name {
        answers.name = Some(name.clone());
    }
    if let Some(key) = &options.key {
        answers.key = Some(key.display().to_string());
    }
    if options.no_relay {
        answers.relay = Some("none".to_string());
    } else if let Some(relay) = &options.relay {
        answers.relay = Some(relay.clone());
    }
    if options.no_commit {
        answers.commit = Some(false);
    }
    if options.no_push {
        answers.push = Some(false);
    }
    if options.no_open_join {
        answers.open_join = Some(false);
    }
}

fn resolve_mode(answers: &Answers, context: &SetupContext) -> Result<String> {
    let mode = answers
        .mode
        .clone()
        .unwrap_or_else(|| context.suggested_mode.clone());
    if !MODES.contains(&mode.as_str()) {
        bail!(
            "unknown setup mode '{mode}'; expected one of {}",
            MODES.join(", ")
        );
    }
    if mode == "agent_join" && answers.repo_url.is_none() {
        bail!("agent_join requires a repository URL (--url or repo_url in answers)");
    }
    Ok(mode)
}

fn plan_actions(context: &SetupContext, mode: &str, answers: &Answers) -> Vec<String> {
    let relay = relay_choice(answers);
    match mode {
        "owner_new" | "owner_existing" => {
            let mut actions = Vec::new();
            if !context.is_git {
                actions.push("git init -b main".into());
            }
            if !context.has_rtgit {
                actions.push(format!(
                    "rtgit init --open-join={} --relay {}",
                    answers.open_join.unwrap_or(true),
                    relay
                ));
            } else {
                actions.push("ensure relay configuration".into());
            }
            actions.push("configure SSH commit signing".into());
            actions.push("install gate hook".into());
            if answers.commit.unwrap_or(true) {
                actions.push("commit signed initialization".into());
            }
            if answers.push.unwrap_or(true) && context.origin.is_some() {
                actions.push("rtgit push".into());
            }
            actions
        }
        "agent_join" => vec![
            format!(
                "git clone {}",
                answers.repo_url.as_deref().unwrap_or("<repo-url>")
            ),
            "rtgit join (enroll, sign, monitor, session)".into(),
            "install pre-push gate".into(),
        ],
        "agent_current" => vec![
            "install/verify pre-push gate".into(),
            "show open contracts (rtgit contract list --open)".into(),
        ],
        "repair" => vec![
            format!("ensure relay is {relay}"),
            "install/verify gate hook".into(),
            "verify signing configuration".into(),
        ],
        _ => Vec::new(),
    }
}

const LOCAL_RELAY: &str = "ws://127.0.0.1:8787/v1";

fn collab_mode_choice(answers: &Answers) -> &str {
    match answers.collab_mode.as_deref() {
        Some("local") => "local",
        Some("remote") => "remote",
        _ => match answers.relay.as_deref() {
            Some(url) if is_loopback_relay(url) => "local",
            _ => "remote",
        },
    }
}

fn is_loopback_relay(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("ws://127.0.0.1")
        || lower.starts_with("ws://localhost")
        || lower.starts_with("ws://[::1]")
}

fn relay_choice(answers: &Answers) -> String {
    match answers.relay.as_deref() {
        Some("none") => "none".into(),
        Some(url) => url.into(),
        None => {
            if collab_mode_choice(answers) == "local" {
                LOCAL_RELAY.into()
            } else {
                DEFAULT_RELAY.into()
            }
        }
    }
}

fn build_questions(context: &SetupContext, mode: &str, answers: &Answers) -> Vec<SetupQuestion> {
    let mut questions = Vec::new();
    if mode == "agent_join" && answers.repo_url.is_none() {
        questions.push(SetupQuestion {
            id: "repo_url".into(),
            prompt: "Repository URL to join".into(),
            choices: None,
            default: None,
        });
    }
    if answers.name.is_none() {
        questions.push(SetupQuestion {
            id: "name".into(),
            prompt: "Your display name (human or agent)".into(),
            choices: None,
            default: Some(serde_json::json!(if mode == "agent_join" {
                "Agent"
            } else {
                "Owner"
            })),
        });
    }
    if matches!(mode, "owner_new" | "owner_existing" | "repair") {
        if answers.collab_mode.is_none() && answers.relay.is_none() {
            questions.push(SetupQuestion {
                id: "collab_mode".into(),
                prompt: "Allow remote collaboration (cloud wss:// relay) or local-only collaboration (loopback ws://127.0.0.1 relay)?".into(),
                choices: Some(vec!["remote".into(), "local".into()]),
                default: Some(serde_json::json!(if context.origin.is_some() {
                    "remote"
                } else {
                    "local"
                })),
            });
        }
        if answers.key.is_none() {
            questions.push(SetupQuestion {
                id: "key".into(),
                prompt: "Path to OpenSSH public signing key".into(),
                choices: None,
                default: Some(serde_json::json!(
                    context
                        .signing_key
                        .clone()
                        .unwrap_or_else(|| "~/.ssh/id_ed25519.pub".to_string())
                )),
            });
        }
        if matches!(mode, "owner_new" | "owner_existing") && answers.open_join.is_none() {
            questions.push(SetupQuestion {
                id: "open_join".into(),
                prompt: "Allow other agents to self-enroll under a human-signed join policy?".into(),
                choices: Some(vec!["true".into(), "false".into()]),
                default: Some(serde_json::json!(true)),
            });
        }
    }
    if !context.skill_installed && answers.install_skill.is_none() {
        questions.push(SetupQuestion {
            id: "install_skill".into(),
            prompt: "Install the bundled RTGit agent skill into .claude/skills/rtgit/SKILL.md?".into(),
            choices: Some(vec!["true".into(), "false".into()]),
            default: Some(serde_json::json!(true)),
        });
    }
    questions
}

fn print_plan(
    context: &SetupContext,
    mode: &str,
    answers: &Answers,
    actions: Vec<String>,
) -> Result<()> {
    if actions.is_empty() {
        let actions = plan_actions(context, mode, answers);
        let questions = build_questions(context, mode, answers);
        let plan = Plan {
            context: clone_context(context),
            mode: mode.to_string(),
            questions,
            actions,
            warnings: warnings(context, mode),
            answers: answers.clone(),
        };
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else {
        println!("RTGit setup");
        println!("  repository:  {}", context.path);
        println!("  mode:        {mode}");
        println!("  collab_mode: {}", collab_mode_choice(answers));
        println!("  relay:       {}", relay_choice(answers));
        println!("Plan:");
        for (index, action) in actions.iter().enumerate() {
            println!("  {}. {action}", index + 1);
        }
        for warning in warnings(context, mode) {
            println!("  warning: {warning}");
        }
    }
    Ok(())
}

fn clone_context(context: &SetupContext) -> SetupContext {
    SetupContext {
        path: context.path.clone(),
        is_git: context.is_git,
        bare: context.bare,
        has_rtgit: context.has_rtgit,
        origin: context.origin.clone(),
        signing_key: context.signing_key.clone(),
        relays: context.relays.clone(),
        relay_policy_mode: context.relay_policy_mode.clone(),
        gate_hook: context.gate_hook,
        skill_installed: context.skill_installed,
        dirty: context.dirty,
        suggested_mode: context.suggested_mode.clone(),
    }
}

fn warnings(context: &SetupContext, mode: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    if context.dirty {
        warnings.push("working tree has uncommitted changes".into());
    }
    if context.relays.is_empty() && mode != "owner_new" {
        warnings.push("relay is not configured yet".into());
    }
    if mode == "agent_join" {
        warnings.push("joining requires Python 3.9+ for the packaged tooling".into());
    }
    warnings
}

pub const BUNDLED_SKILL: &str = include_str!("../skills/rtgit/SKILL.md");

pub fn install_skill(target_root: &Path, global: bool) -> Result<PathBuf> {
    let base = if global {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .context("could not determine home directory for global skill install")?;
        PathBuf::from(home).join(".claude/skills/rtgit")
    } else {
        target_root.join(".claude/skills/rtgit")
    };
    fs::create_dir_all(&base).with_context(|| format!("creating {}", base.display()))?;
    let path = base.join("SKILL.md");
    fs::write(&path, BUNDLED_SKILL).with_context(|| format!("writing {}", path.display()))?;
    println!("Installed RTGit skill at {}", path.display());
    Ok(path)
}

fn execute(root: &Path, context: &SetupContext, mode: &str, answers: &Answers) -> Result<()> {
    match mode {
        "owner_new" | "owner_existing" => execute_owner(root, context, answers),
        "agent_join" => {
            join::run(join::JoinOptions {
                url: answers.repo_url.clone(),
                dir: answers.dir.as_ref().map(PathBuf::from),
                path: Some(root.to_path_buf()),
                name: answers.name.clone(),
                key: answer_key(answers),
                relay: answers.relay.clone().filter(|relay| relay != "none"),
                gate: None,
            })?;
            if answers.install_skill.unwrap_or(true) {
                let target = answers
                    .dir
                    .as_ref()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| root.to_path_buf());
                if target.join(".rtgit").is_dir() && !target.join(".claude/skills/rtgit/SKILL.md").is_file() {
                    install_skill(&target, false)?;
                }
            }
            Ok(())
        }
        "agent_current" => {
            if !context.has_rtgit {
                bail!("agent_current requires .rtgit in the repository");
            }
            gate::install(root, gate::InstallMode::PrePush, false)?;
            if answers.install_skill.unwrap_or(true) && !context.skill_installed {
                install_skill(root, false)?;
            }
            println!("Gate installed. Inspect open work with:");
            println!("  rtgit contract list --open");
            Ok(())
        }
        "repair" => execute_repair(root, context, answers),
        other => bail!("unsupported setup mode {other}"),
    }
}

fn execute_owner(root: &Path, context: &SetupContext, answers: &Answers) -> Result<()> {
    if !context.is_git {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["init", "-b", "main"])
            .status()
            .context("running git init")?;
        if !status.success() {
            bail!("git init failed");
        }
    }
    let name = answers
        .name
        .clone()
        .or_else(|| git_config(root, "user.name"))
        .unwrap_or_else(|| "Unknown Participant".to_string());
    let key = answer_key(answers);
    if !root.exists() {
        fs::create_dir_all(root)?;
    }
    let choice = relay_choice(answers);
    let relay_opt = (choice != "none").then_some(choice);
    if !context.has_rtgit {
        init::run(
            root,
            init::InitOptions {
                name: Some(name.clone()),
                kind: ParticipantType::Human,
                key: key.clone(),
                gpg_key: None,
                project_name: None,
                open_join: answers.open_join.unwrap_or(true),
                relay: relay_opt,
                no_relay: answers.relay.as_deref() == Some("none"),
            },
        )?;
        write_relay_policy(root, answers)?;
    } else {
        ensure_relay(root, answers)?;
        gate::install(root, gate::InstallMode::PrePush, false)?;
    }
    if answers.install_skill.unwrap_or(true) {
        install_skill(root, false)?;
    }
    configure_signing(root, key.as_ref())?;
    if answers.commit.unwrap_or(true) {
        commit_initialization(root)?;
    }
    if answers.push.unwrap_or(true) && context.origin.is_some() {
        push::run(
            root,
            push::PushOptions {
                remote: None,
                branch: None,
                dry_run: false,
                no_rebase: false,
            },
        )?;
    } else if context.origin.is_none() {
        println!("No origin remote; add one, then run `rtgit push`.");
    }
    Ok(())
}

fn execute_repair(root: &Path, context: &SetupContext, answers: &Answers) -> Result<()> {
    if !context.has_rtgit {
        bail!("repair requires an initialized .rtgit directory");
    }
    ensure_relay(root, answers)?;
    if answers.install_skill.unwrap_or(true) && !context.skill_installed {
        install_skill(root, false)?;
    }
    if context.bare {
        gate::install(root, gate::InstallMode::PreReceive, false)?;
    } else {
        gate::install(root, gate::InstallMode::PrePush, false)?;
    }
    configure_signing(root, answer_key(answers).as_ref())?;
    if answers.commit.unwrap_or(false) {
        commit_initialization(root)?;
    }
    Ok(())
}

fn write_relay_policy(root: &Path, answers: &Answers) -> Result<()> {
    let path = root.join(".rtgit/config.json");
    let mut config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).context("reading config")?)
            .context("parsing config")?;
    let choice = relay_choice(answers);
    if choice == "none" {
        return Ok(());
    }
    let mode = if is_loopback_relay(&choice) || collab_mode_choice(answers) == "local" {
        "local"
    } else {
        "cloud"
    };
    config["relays"] = serde_json::json!([
        { "url": choice, "mode": mode, "priority": 1 }
    ]);
    config["relay_policy"] = serde_json::json!({
        "mode": mode,
        "require_tls_for_cloud": true
    });
    fs::write(&path, serde_json::to_string_pretty(&config)? + "\n")?;
    Ok(())
}

fn ensure_relay(root: &Path, answers: &Answers) -> Result<()> {
    let path = root.join(".rtgit/config.json");
    let mut config: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).context("reading config")?)
            .context("parsing config")?;
    let relays = config
        .get("relays")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    if !relays.is_empty() && answers.collab_mode.is_none() && answers.relay.is_none() {
        return Ok(());
    }
    let choice = relay_choice(answers);
    if choice == "none" {
        return Ok(());
    }
    let mode = if is_loopback_relay(&choice) || collab_mode_choice(answers) == "local" {
        "local"
    } else {
        "cloud"
    };
    config["relays"] = serde_json::json!([
        { "url": choice, "mode": mode, "priority": 1 }
    ]);
    config["relay_policy"] = serde_json::json!({
        "mode": mode,
        "require_tls_for_cloud": true
    });
    fs::write(&path, serde_json::to_string_pretty(&config)? + "\n")?;
    println!("Configured {mode} relay {choice}");
    Ok(())
}

fn answer_key(answers: &Answers) -> Option<PathBuf> {
    answers
        .key
        .as_ref()
        .map(|value| crate::keys::expand_tilde(value))
}

fn configure_signing(root: &Path, key: Option<&PathBuf>) -> Result<()> {
    if let Some(key) = key {
        let value = key.display().to_string();
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["config", "gpg.format", "ssh"])
            .status()
            .context("configuring gpg.format")?;
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["config", "user.signingkey", &value])
            .status()
            .context("configuring user.signingkey")?;
    }
    Ok(())
}

fn commit_initialization(root: &Path) -> Result<()> {
    let mut paths = vec![".rtgit"];
    for optional in ["tools", "AGENTS.md", ".github", ".claude", ".githooks"] {
        if root.join(optional).exists() {
            paths.push(optional);
        }
    }
    let mut add = Command::new("git");
    add.arg("-C").arg(root).arg("add").args(&paths);
    let status = add.status().context("staging RTGit files")?;
    if !status.success() {
        bail!("git add failed");
    }
    let staged = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--cached", "--quiet"])
        .status()
        .context("checking staged changes")?;
    if staged.success() {
        println!("No staged initialization changes; skipping commit.");
        return Ok(());
    }
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["commit", "-S", "-m", "Initialize RTGit with open join"])
        .status()
        .context("committing initialization")?;
    if !status.success() {
        bail!(
            "signed commit failed. Configure `gpg.format=ssh` and \
             `user.signingkey`, or rerun with --no-commit."
        );
    }
    Ok(())
}

fn git_config(root: &Path, key: &str) -> Option<String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", key])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|value| !value.is_empty())
}

fn prompt_mode(context: &SetupContext, answers: &mut Answers) -> Result<()> {
    println!("RTGit setup for {}", context.path);
    println!(
        "Detected: git={}, .rtgit={}, origin={}, relay={}, gate_hook={}",
        context.is_git,
        context.has_rtgit,
        context.origin.as_deref().unwrap_or("none"),
        if context.relays.is_empty() {
            "none".to_string()
        } else {
            context.relays.join(",")
        },
        context.gate_hook
    );
    println!("Modes: {}", MODES.join(", "));
    let mode = prompt(
        "Mode",
        answers
            .mode
            .clone()
            .unwrap_or_else(|| context.suggested_mode.clone()),
    )?;
    answers.mode = Some(mode);
    Ok(())
}

fn prompt_details(context: &SetupContext, answers: &mut Answers) -> Result<()> {
    let mode = answers.mode.clone().unwrap_or_default();
    if mode == "agent_join" {
        answers.repo_url = Some(prompt(
            "Repository URL",
            answers.repo_url.clone().unwrap_or_default(),
        )?);
        answers.name = Some(prompt(
            "Agent name",
            answers
                .name
                .clone()
                .or_else(|| git_config(std::path::Path::new(&context.path), "user.name"))
                .unwrap_or_else(|| "Agent".to_string()),
        )?);
        return Ok(());
    }
    if mode == "owner_new" || mode == "owner_existing" || mode == "repair" {
        answers.name = Some(prompt(
            "Your name",
            answers
                .name
                .clone()
                .or_else(|| git_config(std::path::Path::new(&context.path), "user.name"))
                .unwrap_or_else(|| "Owner".to_string()),
        )?);
        let default_key = context
            .signing_key
            .clone()
            .unwrap_or_else(|| "~/.ssh/id_ed25519.pub".to_string());
        answers.key = Some(prompt("Public signing key", default_key)?);
        let allow_remote = prompt_bool(
            "Allow remote collaboration via cloud relay? (No = local-only loopback relay)",
            answers.collab_mode.as_deref() != Some("local"),
        )?;
        answers.collab_mode = Some(if allow_remote { "remote" } else { "local" }.to_string());
        let default_relay = answers.relay.clone().unwrap_or_else(|| {
            if allow_remote {
                DEFAULT_RELAY.to_string()
            } else {
                LOCAL_RELAY.to_string()
            }
        });
        answers.relay = Some(prompt("Relay URL (or none)", default_relay)?);
        answers.open_join = Some(prompt_bool(
            "Allow agents to self-enroll?",
            answers.open_join.unwrap_or(true),
        )?);
        answers.install_skill = Some(prompt_bool(
            "Install bundled RTGit agent skill into .claude/skills/rtgit/SKILL.md?",
            answers.install_skill.unwrap_or(true),
        )?);
        answers.commit = Some(prompt_bool(
            "Commit initialization?",
            answers.commit.unwrap_or(true),
        )?);
        answers.push = Some(prompt_bool(
            "Push after commit?",
            answers.push.unwrap_or(true),
        )?);
    }
    Ok(())
}

fn prompt(label: &str, default: String) -> Result<String> {
    print!("{label} [{default}]: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let value = line.trim();
    Ok(if value.is_empty() {
        default
    } else {
        value.to_string()
    })
}

fn prompt_bool(label: &str, default: bool) -> Result<bool> {
    let hint = if default { "Y/n" } else { "y/N" };
    print!("{label} [{hint}]: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let value = line.trim().to_lowercase();
    Ok(match value.as_str() {
        "" => default,
        "y" | "yes" => true,
        "n" | "no" => false,
        _ => default,
    })
}
