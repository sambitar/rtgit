use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use model::ParticipantType;
use rtgit::{
    announce, audit, check, contract, design_check, feed, gate, git, inbox, init, join, model,
    project_map, push, relay, schema, session, setup, validate,
};
use std::path::{Path, PathBuf};
use validate::Level;

#[derive(Parser)]
#[command(
    name = "rtgit",
    version,
    about = "Reference client for the RTGit protocol"
)]
struct Cli {
    /// Repository directory (default: current directory)
    #[arg(long, global = true)]
    path: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create .rtgit/ in a Git repository
    Init {
        /// Participant display name
        #[arg(long)]
        name: Option<String>,
        /// Participant type: human, ai, or automation
        #[arg(long = "type", default_value = "human")]
        participant_type: String,
        /// Path to an OpenSSH public key
        #[arg(long)]
        key: Option<PathBuf>,
        /// GPG key id or fingerprint (instead of --key)
        #[arg(long = "gpg-key")]
        gpg_key: Option<String>,
        /// Project name recorded in config.json
        #[arg(long = "project-name")]
        project_name: Option<String>,
        /// Write a human-signed open join policy for agent self-enrollment
        #[arg(long)]
        open_join: bool,
        /// Relay URL to write into config (default: the public demo relay)
        #[arg(long)]
        relay: Option<String>,
        /// Do not configure a relay; useful for offline or private setups
        #[arg(long = "no-relay")]
        no_relay: bool,
    },
    /// Context-aware setup: owner, join, repair, with plan/answers modes
    Setup {
        /// Print the detected context and plan as JSON; do not modify anything
        #[arg(long)]
        plan: bool,
        /// Print JSON (with --plan)
        #[arg(long)]
        json: bool,
        /// Apply answers from a JSON file
        #[arg(long)]
        answers: Option<PathBuf>,
        /// Accept detected defaults without prompting
        #[arg(long)]
        yes: bool,
        /// owner_new, owner_existing, agent_join, agent_current, or repair
        #[arg(long)]
        mode: Option<String>,
        /// Repository URL for agent_join
        #[arg(long)]
        url: Option<String>,
        /// Clone directory for agent_join
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        key: Option<PathBuf>,
        /// Relay URL, or "none"
        #[arg(long)]
        relay: Option<String>,
        #[arg(long = "no-relay")]
        no_relay: bool,
        #[arg(long = "no-commit")]
        no_commit: bool,
        #[arg(long = "no-push")]
        no_push: bool,
        #[arg(long = "no-open-join")]
        no_open_join: bool,
    },
    /// Validate pushes or install gate hooks
    Gate {
        #[command(subcommand)]
        command: GateCommand,
    },
    /// Clone/join a repository and install the local gate
    Join {
        /// Repository URL to clone; omit when joining the current repository
        url: Option<String>,
        /// Clone target directory (defaults to the repository name)
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        key: Option<PathBuf>,
        #[arg(long)]
        relay: Option<String>,
        /// Advanced: explicit gate path/URL override
        #[arg(long)]
        gate: Option<String>,
    },
    /// Validate, fetch, rebase/re-sign, push, and verify
    Push {
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        branch: Option<String>,
        #[arg(long = "dry-run")]
        dry_run: bool,
        #[arg(long = "no-rebase")]
        no_rebase: bool,
    },
    /// Create and manage contracts
    Contract {
        #[command(subcommand)]
        command: ContractCommand,
    },
    /// Propose, approve, and list project-map relations
    Map {
        #[command(subcommand)]
        command: MapCommand,
    },
    /// Manage local session presence
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    /// Unified activity feed: contracts, transitions, negotiations, sessions
    Feed {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Only entries at or after this RFC3339 timestamp
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read or block on a durable agent inbox
    Inbox {
        /// Block until a matching event arrives
        #[arg(long)]
        wait: bool,
        /// Participant id (defaults to the signing actor)
        #[arg(long)]
        participant: Option<String>,
        /// Filter by event kind (repeatable or comma-separated)
        #[arg(long = "kind")]
        kinds: Vec<String>,
        /// Filter by contract id
        #[arg(long)]
        contract: Option<String>,
        /// Start at this byte offset instead of the current end of file
        #[arg(long)]
        since: Option<u64>,
        /// Exit with status 2 after this many seconds without an event
        #[arg(long)]
        timeout: Option<u64>,
        /// Pretty-print the matching event as JSON
        #[arg(long)]
        json: bool,
    },
    /// Run the authenticated per-repository relay
    Relay {
        /// Optional `serve` action; `rtgit relay` and `rtgit relay serve` are equivalent
        #[arg(value_name = "ACTION")]
        action: Option<String>,
        #[arg(long, default_value = "127.0.0.1:8787")]
        bind: String,
        /// Repository whose .rtgit registry authenticates connections
        #[arg(long = "repo-root", default_value = ".")]
        repo_root: std::path::PathBuf,
        /// Environment variable holding an optional outer bearer token
        #[arg(long = "auth-token-env")]
        auth_token_env: Option<String>,
        #[arg(long = "max-connections", default_value_t = 100)]
        max_connections: usize,
        #[arg(long = "buffer-size", default_value_t = 500)]
        buffer_size: usize,
    },
    /// Watch relay announcements
    Watch {
        #[arg(long)]
        relay: Option<String>,
        #[arg(long)]
        json: bool,
        /// Replay buffered announcements from seq 0 on initial connect
        #[arg(long)]
        replay: bool,
        /// Replay buffered announcements strictly after this sequence number
        #[arg(long = "since-seq")]
        since_seq: Option<u64>,
    },
    /// Publish announcements
    Announce {
        #[command(subcommand)]
        command: AnnounceCommand,
    },
    /// Send a signed negotiation message about a contract
    Negotiate {
        #[arg(long)]
        contract: String,
        #[arg(long = "to")]
        to: Option<String>,
        #[arg(long)]
        message: String,
        /// Optional proposed commit to discuss
        #[arg(long = "proposal")]
        proposal: Option<String>,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
    },
    /// Announce availability, busy, or unavailability for handoff
    Available {
        /// available, busy, or unavailable
        #[arg(long, default_value = "available")]
        state: String,
        #[arg(long)]
        message: Option<String>,
        /// Contract being worked on (required for busy)
        #[arg(long)]
        contract: Option<String>,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
    },
    /// Validate RTGit files against the protocol
    Validate,
    /// Report derived claim conflicts and dependency states
    Check {
        /// Emit a JSON report
        #[arg(long)]
        json: bool,
        /// Exit with status 1 when conflicts are present
        #[arg(long = "fail-on-conflict")]
        fail_on_conflict: bool,
    },
    /// Lint design documents for structure, links, and contradictory errors
    DesignCheck {
        #[arg(long, default_value = "design")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Audit historical commit signatures and authorization
    Audit {
        /// Emit a JSON report
        #[arg(long)]
        json: bool,
    },
    /// Validate raw repository files against the JSON Schemas
    SchemaCheck {
        /// Emit a JSON report
        #[arg(long)]
        json: bool,
    },
    /// Install or print the bundled RTGit agent skill
    Skill {
        #[command(subcommand)]
        command: SkillCommand,
    },
}

#[derive(Subcommand)]
enum SkillCommand {
    /// Install the bundled SKILL.md into the repository or ~/.claude/skills/rtgit
    Install {
        /// Install globally under ~/.claude/skills/rtgit/SKILL.md
        #[arg(long)]
        global: bool,
        /// Target repository directory (defaults to --path or current directory)
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Print the bundled SKILL.md to stdout
    Show,
}

#[derive(Subcommand)]
enum GateCommand {
    /// Validate a push range or Git hook stdin
    Check {
        /// Read Git pre-receive lines from stdin
        #[arg(long = "pre-receive")]
        pre_receive: bool,
        /// Read Git pre-push lines from stdin
        #[arg(long = "pre-push")]
        pre_push: bool,
        /// Validate an explicit base..head (or single head) range
        #[arg(long)]
        range: Option<String>,
    },
    /// Install hooks or a GitHub Actions workflow
    Install {
        /// pre-receive, pre-push, or github-action
        #[arg(long, default_value = "pre-receive")]
        mode: String,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum ContractCommand {
    /// Create a proposed contract and commit it
    New {
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: String,
        #[arg(long)]
        objective: String,
        /// Claim as mode:type:value (repeatable), e.g. exclusive:file_glob:src/auth/**
        #[arg(long = "claim")]
        claims: Vec<String>,
        /// Assignee participant id (repeatable; defaults to the actor)
        #[arg(long = "assignee")]
        assignees: Vec<String>,
        /// Leave the proposed contract unassigned so an eligible agent can claim it
        #[arg(long)]
        unassigned: bool,
        /// Require passing structured check evidence before completion
        #[arg(long = "require-test-evidence")]
        require_test_evidence: bool,
        /// Create directly in `active` (requires self_accept and trust)
        #[arg(long)]
        active: bool,
        /// Scope the contract to this session (defaults to the actor's live session)
        #[arg(long)]
        session: Option<String>,
        /// RFC3339 expiry for a session-scoped contract (default 12h)
        #[arg(long = "expires-at")]
        expires_at: Option<String>,
        /// Create a standing contract instead of a session-scoped one
        #[arg(long)]
        standing: bool,
        /// Acting participant id (defaults to the Git signing key's participant)
        #[arg(long = "as")]
        actor: Option<String>,
        /// Commit without a Git signature (non-conforming)
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// List contracts with filters
    List {
        /// Status filter (repeatable or comma-separated)
        #[arg(long = "status")]
        statuses: Vec<String>,
        /// Only contracts assigned to this participant
        #[arg(long)]
        assignee: Option<String>,
        /// Only contracts with no assignees
        #[arg(long)]
        unassigned: bool,
        /// Only proposed, unassigned contracts that can be claimed
        #[arg(long)]
        open: bool,
        #[arg(long)]
        json: bool,
    },
    /// Claim an unassigned proposed contract
    Claim {
        contract_id: String,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// Replace a contract from a JSON file, enforcing re-acceptance rules
    Update {
        contract_id: String,
        /// Path to the full updated contract JSON, or - for stdin
        #[arg(long)]
        file: PathBuf,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// Change a contract's status
    Transition {
        contract_id: String,
        /// Target status
        status: String,
        #[arg(long = "superseded-by")]
        superseded_by: Option<String>,
        /// Push the transition (and verify gate main) after committing
        #[arg(long)]
        push: bool,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// Attach structured test/check evidence to a contract
    Evidence {
        contract_id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        command: String,
        /// pass or fail
        #[arg(long, default_value = "pass")]
        result: String,
        /// Commit OID the evidence applies to (defaults to HEAD)
        #[arg(long)]
        commit: Option<String>,
        /// Short human-readable result summary
        #[arg(long)]
        summary: Option<String>,
        /// RFC3339 timestamp (defaults to now)
        #[arg(long)]
        at: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// Mark a completed contract verified
    Verify {
        contract_id: String,
        /// Commit being verified (defaults to the contract's last commit)
        #[arg(long)]
        commit: Option<String>,
        /// review, automated, or self
        #[arg(long, default_value = "review")]
        method: String,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
}

#[derive(Subcommand)]
enum MapCommand {
    /// Propose a relation (any participant)
    Add {
        #[arg(long = "from")]
        from: String,
        #[arg(long = "to")]
        to: String,
        #[arg(long = "type")]
        relation_type: String,
        #[arg(long)]
        rationale: String,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// Approve or reject a relation (human with map.approve)
    Approve {
        relation_id: String,
        #[arg(long)]
        reject: bool,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long = "no-sign")]
        no_sign: bool,
    },
    /// List relations
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SessionCommand {
    /// Declare a session
    Start {
        #[arg(long)]
        environment: Option<String>,
        #[arg(long)]
        ide: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long)]
        relay: Option<String>,
    },
    /// Renew a session lease
    Heartbeat {
        session_id: String,
        #[arg(long)]
        idle: bool,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long)]
        relay: Option<String>,
    },
    /// Close a session
    Stop {
        session_id: String,
        #[arg(long = "as")]
        actor: Option<String>,
        #[arg(long)]
        relay: Option<String>,
    },
    /// List sessions and derived states
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum AnnounceCommand {
    /// Announce a signed commit
    Commit {
        oid: String,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long = "ref")]
        ref_name: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
    },
    /// Announce an enrolled participant so watchers recognize them
    Enrollment {
        participant: String,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
    },
    /// Announce your own self-enrollment under the join policy
    Join {
        #[arg(long)]
        relay: Option<String>,
        #[arg(long = "as")]
        actor: Option<String>,
    },
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Init {
            name,
            participant_type,
            key,
            gpg_key,
            project_name,
            open_join,
            relay,
            no_relay,
        } => {
            let kind = parse_participant_type(&participant_type)?;
            let cwd = match &cli.path {
                Some(path) => path.clone(),
                None => std::env::current_dir()?,
            };
            init::run(
                &cwd,
                init::InitOptions {
                    name,
                    kind,
                    key,
                    gpg_key,
                    project_name,
                    open_join,
                    relay,
                    no_relay,
                },
            )
        }
        Command::Setup {
            plan,
            json,
            answers,
            yes,
            mode,
            url,
            dir,
            name,
            key,
            relay,
            no_relay,
            no_commit,
            no_push,
            no_open_join,
        } => {
            let root = match cli.path.clone() {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            setup::run(
                &root,
                setup::SetupOptions {
                    plan: plan || json,
                    answers,
                    yes,
                    mode,
                    url,
                    dir,
                    name,
                    key,
                    relay,
                    no_relay,
                    no_commit,
                    no_push,
                    no_open_join,
                },
            )
        }
        Command::Gate { command } => {
            let root = match cli.path.clone() {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            match command {
                GateCommand::Check {
                    pre_receive,
                    pre_push,
                    range,
                } => {
                    let mode = if pre_receive {
                        gate::CheckMode::PreReceive
                    } else if pre_push {
                        gate::CheckMode::PrePush
                    } else if let Some(range) = range {
                        let (base, head) = match range.split_once("..") {
                            Some((base, head)) => (
                                (!base.is_empty()).then(|| base.to_string()),
                                head.to_string(),
                            ),
                            None => (None, range),
                        };
                        gate::CheckMode::Range { base, head }
                    } else {
                        bail!(
                            "gate check needs --pre-receive, --pre-push, or --range <base>..<head>"
                        );
                    };
                    gate::check(&root, mode)
                }
                GateCommand::Install { mode, force } => {
                    let mode = match mode.as_str() {
                        "pre-receive" => gate::InstallMode::PreReceive,
                        "pre-push" => gate::InstallMode::PrePush,
                        "github-action" => gate::InstallMode::GithubAction,
                        other => bail!(
                            "unknown gate install mode '{other}'; use pre-receive, pre-push, or github-action"
                        ),
                    };
                    gate::install(&root, mode, force)
                }
            }
        }
        Command::Join {
            url,
            dir,
            name,
            key,
            relay,
            gate,
        } => join::run(join::JoinOptions {
            url,
            dir,
            path: cli.path,
            name,
            key,
            relay,
            gate,
        }),
        Command::Push {
            remote,
            branch,
            dry_run,
            no_rebase,
        } => {
            let root = find_root(cli.path.as_deref())?;
            push::run(
                &root,
                push::PushOptions {
                    remote,
                    branch,
                    dry_run,
                    no_rebase,
                },
            )
        }
        Command::Contract { command } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let state = validate::State::load(&root)?;
            match command {
                ContractCommand::New {
                    title,
                    description,
                    objective,
                    claims,
                    assignees,
                    unassigned,
                    require_test_evidence,
                    active,
                    session,
                    expires_at,
                    standing,
                    actor,
                    no_sign,
                } => contract::new(
                    &root,
                    &state,
                    contract::NewOptions {
                        title,
                        description,
                        objective,
                        claims,
                        assignees,
                        unassigned,
                        session_id: session,
                        expires_at,
                        standing,
                        as_participant: actor,
                        active,
                        require_test_evidence,
                        no_sign,
                    },
                ),
                ContractCommand::List {
                    statuses,
                    assignee,
                    unassigned,
                    open,
                    json,
                } => contract::list(
                    &state,
                    contract::ListOptions {
                        statuses,
                        assignee,
                        unassigned,
                        open,
                        json,
                    },
                ),
                ContractCommand::Claim {
                    contract_id,
                    actor,
                    no_sign,
                } => contract::claim(
                    &root,
                    &state,
                    contract::ClaimOptions {
                        contract_id,
                        as_participant: actor,
                        no_sign,
                    },
                ),
                ContractCommand::Update {
                    contract_id,
                    file,
                    actor,
                    no_sign,
                } => contract::update(
                    &root,
                    &state,
                    contract::UpdateOptions {
                        contract_id,
                        file,
                        as_participant: actor,
                        no_sign,
                    },
                ),
                ContractCommand::Transition {
                    contract_id,
                    status,
                    superseded_by,
                    push,
                    actor,
                    no_sign,
                } => contract::transition(
                    &root,
                    &state,
                    contract::TransitionOptions {
                        contract_id,
                        status,
                        superseded_by,
                        as_participant: actor,
                        no_sign,
                        push,
                    },
                ),
                ContractCommand::Evidence {
                    contract_id,
                    name,
                    command,
                    result,
                    commit,
                    summary,
                    at,
                    actor,
                    no_sign,
                } => contract::evidence(
                    &root,
                    &state,
                    contract::EvidenceOptions {
                        contract_id,
                        name,
                        command,
                        result,
                        commit,
                        summary,
                        at,
                        as_participant: actor,
                        no_sign,
                    },
                ),
                ContractCommand::Verify {
                    contract_id,
                    commit,
                    method,
                    actor,
                    no_sign,
                } => contract::verify(
                    &root,
                    &state,
                    contract::VerifyOptions {
                        contract_id,
                        commit,
                        method,
                        as_participant: actor,
                        no_sign,
                    },
                ),
            }
        }
        Command::Map { command } => {
            let root = find_root(cli.path.as_deref())?;
            let state = validate::State::load(&root)?;
            match command {
                MapCommand::Add {
                    from,
                    to,
                    relation_type,
                    rationale,
                    actor,
                    no_sign,
                } => {
                    git::toplevel(&root)?;
                    project_map::add(
                        &root,
                        &state,
                        project_map::AddOptions {
                            from,
                            to,
                            relation_type,
                            rationale,
                            as_participant: actor,
                            no_sign,
                        },
                    )
                }
                MapCommand::Approve {
                    relation_id,
                    reject,
                    actor,
                    no_sign,
                } => {
                    git::toplevel(&root)?;
                    project_map::approve(
                        &root,
                        &state,
                        project_map::ApproveOptions {
                            relation_id,
                            reject,
                            as_participant: actor,
                            no_sign,
                        },
                    )
                }
                MapCommand::List { json } => project_map::list(&state, json),
            }
        }
        Command::Session { command } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let state = validate::State::load(&root)?;
            match command {
                SessionCommand::Start {
                    environment,
                    ide,
                    actor,
                    relay,
                } => session::start(
                    &root,
                    &state,
                    session::StartOptions {
                        environment,
                        ide,
                        as_participant: actor,
                        relay,
                    },
                ),
                SessionCommand::Heartbeat {
                    session_id,
                    idle,
                    actor,
                    relay,
                } => session::heartbeat(
                    &root,
                    &state,
                    &session_id,
                    idle,
                    actor.as_deref(),
                    relay.as_deref(),
                ),
                SessionCommand::Stop {
                    session_id,
                    actor,
                    relay,
                } => session::stop(
                    &root,
                    &state,
                    &session_id,
                    actor.as_deref(),
                    relay.as_deref(),
                ),
                SessionCommand::List { json } => session::list(&root, &state, json),
            }
        }
        Command::Feed { limit, since, json } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let state = validate::State::load(&root)?;
            feed::run(&state, feed::FeedOptions { limit, since, json })
        }
        Command::Inbox {
            wait,
            participant,
            kinds,
            contract,
            since,
            timeout,
            json,
        } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let state = validate::State::load(&root)?;
            inbox::run(
                &root,
                &state,
                inbox::InboxOptions {
                    wait,
                    participant,
                    kinds,
                    contract,
                    since,
                    timeout,
                    json,
                },
            )
        }
        Command::Relay {
            action,
            bind,
            repo_root,
            auth_token_env,
            max_connections,
            buffer_size,
        } => {
            if let Some(action) = action
                && action != "serve"
            {
                anyhow::bail!("unknown relay action '{action}'; expected `serve`");
            }
            let repo_root = if repo_root == std::path::Path::new(".") {
                find_root(cli.path.as_deref())?
            } else {
                repo_root
            };
            relay::serve(relay::ServeOptions {
                bind,
                repo_root,
                auth_token_env,
                max_connections,
                buffer_size,
            })
        }
        Command::Watch {
            relay,
            json,
            replay,
            since_seq,
        } => {
            let root = find_root(cli.path.as_deref())?;
            let mut state = validate::State::load(&root)?;
            let url = announce::configured_relay(&state, relay.as_deref()).ok_or_else(|| {
                anyhow::anyhow!("no relay configured; pass --relay or add one to config.json")
            })?;
            let initial_seq = since_seq.or_else(|| replay.then_some(0));
            announce::watch_from(&mut state, &url, json, initial_seq)
        }
        Command::Announce { command } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let state = validate::State::load(&root)?;
            match command {
                AnnounceCommand::Commit {
                    oid,
                    relay,
                    session,
                    ref_name,
                    actor,
                } => announce::publish_commit(
                    &root,
                    &state,
                    announce::CommitOptions {
                        oid,
                        relay,
                        session_id: session,
                        ref_name,
                        as_participant: actor,
                    },
                ),
                AnnounceCommand::Enrollment {
                    participant,
                    relay,
                    actor,
                } => announce::publish_enrollment(
                    &root,
                    &state,
                    announce::EnrollmentOptions {
                        participant_id: participant,
                        relay,
                        as_participant: actor,
                    },
                ),
                AnnounceCommand::Join { relay, actor } => announce::publish_join(
                    &root,
                    &state,
                    announce::JoinOptions {
                        relay,
                        as_participant: actor,
                    },
                ),
            }
        }
        Command::Negotiate {
            contract,
            to,
            message,
            proposal,
            relay,
            actor,
        } => {
            let root = find_root(cli.path.as_deref())?;
            let state = validate::State::load(&root)?;
            announce::publish_negotiation(
                &root,
                &state,
                announce::NegotiationOptions {
                    contract_id: contract,
                    to,
                    message,
                    proposal_commit: proposal,
                    relay,
                    as_participant: actor,
                },
            )
        }
        Command::Available {
            state,
            message,
            contract,
            relay,
            actor,
        } => {
            let root = find_root(cli.path.as_deref())?;
            let rtgit_state = validate::State::load(&root)?;
            announce::publish_availability(
                &root,
                &rtgit_state,
                announce::AvailabilityOptions {
                    state,
                    message,
                    contract_id: contract,
                    relay,
                    as_participant: actor,
                },
            )
        }
        Command::Validate => {
            let root = find_root(cli.path.as_deref())?;
            let state = validate::State::load(&root)?;
            let report = validate::validate(&state);
            print_issues(&report);
            if report.has_errors() {
                eprintln!(
                    "validation failed: {} error(s), {} warning(s)",
                    report.error_count(),
                    report.warning_count()
                );
                std::process::exit(1);
            }
            println!(
                "OK: {} participant(s), {} contract(s), {} warning(s)",
                state.registry.participants.len(),
                state.contracts.len(),
                report.warning_count()
            );
            Ok(())
        }
        Command::DesignCheck { dir, json } => {
            let root = find_root(cli.path.as_deref())?;
            let dir = if dir.is_absolute() {
                dir
            } else {
                root.join(dir)
            };
            design_check::run(design_check::DesignCheckOptions { dir, json })
        }
        Command::Check {
            json,
            fail_on_conflict,
        } => {
            let root = find_root(cli.path.as_deref())?;
            let state = validate::State::load(&root)?;
            let validation = validate::validate(&state);
            if validation.has_errors() {
                print_issues(&validation);
                bail!("fix validation errors before running check");
            }
            let report = check::run(&state)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_check(&report);
            }
            if fail_on_conflict && !report.conflicts.is_empty() {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Skill { command } => match command {
            SkillCommand::Install { global, dir } => {
                let target = dir
                    .or(cli.path)
                    .unwrap_or_else(|| PathBuf::from("."));
                setup::install_skill(&target, global)?;
                Ok(())
            }
            SkillCommand::Show => {
                print!("{}", setup::BUNDLED_SKILL);
                Ok(())
            }
        },
        Command::SchemaCheck { json } => {
            let root = find_root(cli.path.as_deref())?;
            let report = schema::check_repository(&root)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Schema check: {} file(s), {} error(s)",
                    report.files,
                    report.errors.len()
                );
                for error in &report.errors {
                    println!("  {}: {}", error.file, error.message);
                }
            }
            if !report.errors.is_empty() {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Audit { json } => {
            let root = find_root(cli.path.as_deref())?;
            git::toplevel(&root)?;
            let report = audit::run(&root)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Audit: {} commit(s) touching .rtgit, {} violation(s)",
                    report.commits_checked,
                    report.violations.len()
                );
                for violation in &report.violations {
                    let short = &violation.commit[..violation.commit.len().min(12)];
                    match &violation.file {
                        Some(file) => println!("  {short} {file}: {}", violation.message),
                        None => println!("  {short}: {}", violation.message),
                    }
                }
            }
            if !report.violations.is_empty() {
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

fn parse_participant_type(value: &str) -> Result<ParticipantType> {
    match value {
        "human" => Ok(ParticipantType::Human),
        "ai" => Ok(ParticipantType::Ai),
        "automation" => Ok(ParticipantType::Automation),
        other => bail!("unknown participant type '{other}'; expected human, ai, or automation"),
    }
}

fn find_root(path: Option<&Path>) -> Result<PathBuf> {
    let start = match path {
        Some(path) => path.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let start = start.canonicalize().unwrap_or(start);
    if start.join(".rtgit").is_dir() {
        return Ok(start);
    }
    if let Ok(top) = git::toplevel(&start) {
        let top = top.canonicalize().unwrap_or(top);
        if top.join(".rtgit").is_dir() {
            return Ok(top);
        }
    }
    bail!(
        "no .rtgit found from {} (run `rtgit init` first)",
        start.display()
    )
}

fn print_issues(report: &validate::Report) {
    for issue in &report.issues {
        let label = match issue.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        eprintln!("{label}: {}: {}", issue.file, issue.message);
    }
}

fn print_check(report: &check::CheckReport) {
    println!("Repository: {}", report.repository_id);
    println!();
    println!("Contracts:");
    if report.contracts.is_empty() {
        println!("  (none)");
    }
    for contract in &report.contracts {
        let change = if contract.stored_status == contract.effective_status {
            String::new()
        } else {
            format!(
                " ({} -> {})",
                contract.stored_status, contract.effective_status
            )
        };
        println!(
            "  {}  {}{}",
            contract.contract_id, contract.effective_status, change
        );
        if let Some(reason) = &contract.stale_reason {
            println!("    verification stale: {reason}");
        }
        if contract.unpushed {
            if contract.effective_status == "completed" {
                println!("    [unpushed completed contract!]");
            } else {
                println!("    [unpushed]");
            }
        }
        for claim in &contract.claims {
            let orphaned = if claim.orphaned { "  [orphaned]" } else { "" };
            println!(
                "    {}  {}  {}  {}{}",
                claim.claim_id, claim.mode, claim.resource, claim.state, orphaned
            );
        }
    }
    println!();
    println!("Conflicts:");
    if report.conflicts.is_empty() {
        println!("  none");
    } else {
        for conflict in &report.conflicts {
            println!(
                "  {}/{} ({} {})  vs  {}/{} ({} {})",
                conflict.a_contract,
                conflict.a_claim,
                conflict.a_mode,
                conflict.a_resource,
                conflict.b_contract,
                conflict.b_claim,
                conflict.b_mode,
                conflict.b_resource
            );
        }
    }
    if !report.dependencies.is_empty() {
        println!();
        println!("Dependencies:");
        for dependency in &report.dependencies {
            let blocked = if dependency.blocked { "  [block]" } else { "" };
            println!(
                "  {}/{}  {} {}  {}{}",
                dependency.contract_id,
                dependency.dependency_id,
                dependency.dependency_type,
                dependency.target,
                dependency.state,
                blocked
            );
        }
    }
}
