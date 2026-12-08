use crate::git;
use crate::keys;
use crate::matching;
use crate::model::*;
use crate::validate::{self, State};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub struct NewOptions {
    pub title: String,
    pub description: String,
    pub objective: String,
    pub claims: Vec<String>,
    pub assignees: Vec<String>,
    /// Create an unassigned, proposed contract that an eligible agent can claim.
    pub unassigned: bool,
    pub session_id: Option<String>,
    pub expires_at: Option<String>,
    pub standing: bool,
    pub as_participant: Option<String>,
    pub active: bool,
    pub require_test_evidence: bool,
    pub no_sign: bool,
}

pub struct UpdateOptions {
    pub contract_id: String,
    pub file: PathBuf,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub struct TransitionOptions {
    pub contract_id: String,
    pub status: String,
    pub superseded_by: Option<String>,
    pub as_participant: Option<String>,
    pub no_sign: bool,
    pub push: bool,
}

pub struct ListOptions {
    pub statuses: Vec<String>,
    pub assignee: Option<String>,
    pub unassigned: bool,
    pub open: bool,
    pub json: bool,
}

pub struct ClaimOptions {
    pub contract_id: String,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub struct EvidenceOptions {
    pub contract_id: String,
    pub name: String,
    pub command: String,
    pub result: String,
    pub commit: Option<String>,
    pub summary: Option<String>,
    pub at: Option<String>,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub struct VerifyOptions {
    pub contract_id: String,
    pub commit: Option<String>,
    pub method: String,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub fn list(state: &State, options: ListOptions) -> Result<()> {
    let wanted: Vec<String> = options
        .statuses
        .iter()
        .flat_map(|value| value.split(','))
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    let mut rows = Vec::new();
    for file in &state.contracts {
        let contract = &file.contract;
        if !wanted.is_empty()
            && !wanted
                .iter()
                .any(|status| status == contract.status.as_str())
        {
            continue;
        }
        if let Some(assignee) = &options.assignee
            && !contract.assignees.iter().any(|value| value == assignee)
        {
            continue;
        }
        if options.unassigned && !contract.assignees.is_empty() {
            continue;
        }
        if options.open
            && !(contract.status == ContractStatus::Proposed && contract.assignees.is_empty())
        {
            continue;
        }
        rows.push(serde_json::json!({
            "contract_id": contract.contract_id,
            "status": contract.status.as_str(),
            "title": contract.intent.title,
            "objective": contract.intent.objective,
            "assignees": contract.assignees,
            "claims": contract.scope.claims.iter().map(|claim| {
                serde_json::json!({
                    "mode": claim_mode_name(claim.mode),
                    "resource": matching::resource_label(&claim.resource),
                })
            }).collect::<Vec<_>>(),
            "dependencies": contract.dependencies.len(),
            "expires_at": contract.expires_at,
        }));
    }
    if options.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else if rows.is_empty() {
        println!("(no matching contracts)");
    } else {
        for row in rows {
            println!(
                "{}  {:<10}  {}  assignees: {}",
                row["contract_id"].as_str().unwrap_or(""),
                row["status"].as_str().unwrap_or(""),
                row["title"].as_str().unwrap_or(""),
                row["assignees"]
                    .as_array()
                    .map(|values| values
                        .iter()
                        .filter_map(|value| value.as_str())
                        .collect::<Vec<_>>()
                        .join(", "))
                    .unwrap_or_default()
            );
        }
    }
    Ok(())
}

pub fn claim(root: &Path, state: &State, options: ClaimOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    if !has_cap(actor, "contract.accept") {
        bail!("participant {} lacks contract.accept", actor.participant_id);
    }
    let (mut contract, previous_bytes) = load_contract(root, &options.contract_id)?;
    if contract.status != ContractStatus::Proposed {
        bail!(
            "only proposed contracts can be claimed; {} is {}",
            contract.contract_id,
            contract.status.as_str()
        );
    }
    if !contract.assignees.is_empty() {
        bail!("contract {} already has assignees", contract.contract_id);
    }
    let exclusive = contract
        .scope
        .claims
        .iter()
        .any(|claim| claim.mode != ClaimMode::Observe);
    if exclusive && !has_cap(actor, "code.write") {
        bail!("exclusive/shared claims require code.write");
    }
    contract.assignees = vec![actor.participant_id.clone()];
    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }
    let oid = write_contract_and_commit(
        root,
        &contract,
        Some(&previous_bytes),
        &format!("rtgit: claim contract {}", contract.contract_id),
        !options.no_sign,
    )?;
    println!("Claimed {} ({})", contract.contract_id, short_oid(&oid));
    announce_contract(root, state, actor, &contract, &oid, !options.no_sign);
    Ok(())
}

pub fn new(root: &Path, state: &State, options: NewOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    if !has_cap(actor, "contract.create") {
        bail!("participant {} lacks contract.create", actor.participant_id);
    }

    let claims = options
        .claims
        .iter()
        .map(|spec| parse_claim(spec, &options.title))
        .collect::<Result<Vec<_>>>()?;
    if claims.iter().any(|claim| claim.mode != ClaimMode::Observe) && !has_cap(actor, "code.write")
    {
        bail!(
            "participant {} lacks code.write, which exclusive/shared claims require",
            actor.participant_id
        );
    }

    if options.unassigned && options.active {
        bail!("--unassigned contracts cannot be created directly in active state");
    }
    let assignees = if options.unassigned {
        Vec::new()
    } else if options.assignees.is_empty() {
        vec![actor.participant_id.clone()]
    } else {
        options.assignees.clone()
    };
    for assignee_id in &assignees {
        let assignee = state
            .registry
            .participants
            .iter()
            .find(|participant| &participant.participant_id == assignee_id)
            .with_context(|| format!("assignee {assignee_id} is not enrolled"))?;
        ensure_active(assignee)?;
    }

    let status = if options.active {
        // Humans are governance root and may create an active contract for
        // themselves or an assignee. Agents need the self-accept policy.
        if actor.kind != ParticipantType::Human
            && !(state.config.policy.self_accept && actor.trust == Trust::Trusted)
        {
            bail!("--active requires policy.self_accept and a trusted participant");
        }
        ContractStatus::Active
    } else {
        ContractStatus::Proposed
    };

    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }

    if options.standing && options.session_id.is_some() {
        bail!("--standing and --session are mutually exclusive");
    }
    let session_id = if options.standing {
        None
    } else if let Some(session_id) = options.session_id.clone() {
        // An explicit id must still be a live session owned by this actor;
        // otherwise the contract becomes impossible for an agent to activate.
        if crate::session::live_session(root, state, &session_id, &actor.participant_id).is_none() {
            bail!(
                "session {session_id} is missing, expired, closed, or belongs to \
                 another participant; run `rtgit session start` or \
                 `rtgit session heartbeat <id>`, or pass --standing explicitly"
            );
        }
        Some(session_id)
    } else {
        match crate::session::latest_live(root, state, &actor.participant_id) {
            Some(record) => Some(record.session_id),
            None => bail!(
                "no live session for {}; run `rtgit session start` (or \
                 `rtgit session heartbeat <id>`) before creating a session-scoped \
                 contract, or pass --standing explicitly for a standing contract",
                actor.participant_id
            ),
        }
    };
    let expires_at = if let Some(session_id) = &session_id {
        if !validate::is_prefixed_ulid(session_id, "ses_") {
            bail!("--session must be ses_<ULID>");
        }
        let expires = options
            .expires_at
            .clone()
            .unwrap_or_else(default_session_expiry);
        if OffsetDateTime::parse(&expires, &Rfc3339).is_err() {
            bail!("--expires-at must be an RFC3339 timestamp");
        }
        Some(expires)
    } else {
        if options.expires_at.is_some() {
            bail!("--expires-at requires --session or a live session");
        }
        None
    };

    let contract = Contract {
        protocol: PROTOCOL.to_string(),
        contract_id: format!("ctr_{}", ulid::Ulid::new()),
        repository_id: state.config.repository_id.clone(),
        created_by: actor.participant_id.clone(),
        session_id,
        expires_at,
        assignees,
        intent: Intent {
            title: options.title,
            description: options.description,
            objective: options.objective,
        },
        scope: Scope { claims },
        dependencies: Vec::new(),
        constraints: Constraints {
            allow_create: true,
            allow_delete: false,
            allow_api_breaking_changes: false,
            require_test_evidence: options.require_test_evidence,
        },
        completion: Completion {
            expected_outputs: Vec::new(),
            evidence: Vec::new(),
        },
        status,
        verification: None,
        superseded_by: None,
    };

    let oid = write_contract_and_commit(
        root,
        &contract,
        None,
        &format!("rtgit: create contract {}", contract.contract_id),
        !options.no_sign,
    )?;
    println!(
        "Created contract {} ({})",
        contract.contract_id,
        short_oid(&oid)
    );
    if let (Some(session_id), Some(expires_at)) = (&contract.session_id, &contract.expires_at) {
        println!("Session-scoped: {session_id} until {expires_at}");
    }
    announce_contract(root, state, actor, &contract, &oid, !options.no_sign);
    Ok(())
}

pub fn update(root: &Path, state: &State, options: UpdateOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let (previous, previous_bytes) = load_contract(root, &options.contract_id)?;
    if matches!(
        previous.status,
        ContractStatus::Rejected
            | ContractStatus::Cancelled
            | ContractStatus::Abandoned
            | ContractStatus::Superseded
    ) {
        bail!("contract is closed ({})", previous.status.as_str());
    }

    let text = if options.file == Path::new("-") {
        std::io::read_to_string(std::io::stdin()).context("reading contract from stdin")?
    } else {
        fs::read_to_string(&options.file)
            .with_context(|| format!("reading {}", options.file.display()))?
    };
    let updated: Contract = serde_json::from_str(&text).context("parsing the updated contract")?;

    if updated.contract_id != previous.contract_id {
        bail!("updated contract_id must remain {}", previous.contract_id);
    }
    if updated.repository_id != state.config.repository_id {
        bail!("updated repository_id does not match config.json");
    }
    if updated.protocol != PROTOCOL {
        bail!("updated protocol must be {PROTOCOL}");
    }
    if updated.created_by != previous.created_by {
        bail!("created_by is immutable");
    }
    if updated.verification != previous.verification {
        bail!("verification changes must use `rtgit contract verify`");
    }
    if updated.superseded_by != previous.superseded_by {
        bail!(
            "superseded_by changes must use `rtgit contract transition <id> superseded --superseded-by <id>`"
        );
    }

    let actor_is_assignee = is_assignee(&previous, actor);
    let actor_is_creator = previous.created_by == actor.participant_id;
    let actor_is_admin = has_cap(actor, "contract.admin");
    if !(actor_is_assignee || actor_is_creator || actor_is_admin) {
        bail!("only the creator, an assignee, or contract.admin may update a contract");
    }

    if requires_reacceptance(&previous, &updated) {
        let can_reaccept = has_cap(actor, "contract.accept")
            || (actor_is_creator
                && state.config.policy.self_accept
                && actor.trust == Trust::Trusted);
        let reaccepted = updated.status == ContractStatus::Proposed
            || (matches!(
                updated.status,
                ContractStatus::Accepted | ContractStatus::Active
            ) && can_reaccept);
        if !reaccepted {
            bail!(
                "this update changes assignees or exclusive/shared claims; set status to proposed, or re-accept in the same commit"
            );
        }
    } else if updated.status != previous.status {
        bail!("status changes must use `rtgit contract transition` or `rtgit contract verify`");
    }

    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }

    let oid = write_contract_and_commit(
        root,
        &updated,
        Some(&previous_bytes),
        &format!("rtgit: update contract {}", updated.contract_id),
        !options.no_sign,
    )?;
    println!(
        "Updated contract {} ({})",
        updated.contract_id,
        short_oid(&oid)
    );
    announce_contract(root, state, actor, &updated, &oid, !options.no_sign);
    Ok(())
}

pub fn transition(root: &Path, state: &State, options: TransitionOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let target = parse_status(&options.status)?;
    if target == ContractStatus::Verified {
        bail!("use `rtgit contract verify` to verify a contract");
    }

    let (mut contract, previous_bytes) = load_contract(root, &options.contract_id)?;
    let from = contract.status;
    if matches!(
        from,
        ContractStatus::Rejected
            | ContractStatus::Cancelled
            | ContractStatus::Abandoned
            | ContractStatus::Superseded
    ) {
        bail!("contract is closed ({})", from.as_str());
    }

    let actor_is_assignee = is_assignee(&contract, actor);
    let actor_is_creator = contract.created_by == actor.participant_id;
    let actor_is_admin = has_cap(actor, "contract.admin");
    let can_accept = has_cap(actor, "contract.accept")
        || (actor_is_creator && state.config.policy.self_accept && actor.trust == Trust::Trusted);

    let allowed = match (from, target) {
        (ContractStatus::Proposed, ContractStatus::Accepted) => can_accept,
        (ContractStatus::Proposed, ContractStatus::Rejected) => has_cap(actor, "contract.accept"),
        (ContractStatus::Completed, ContractStatus::Rejected) => has_cap(actor, "contract.verify"),
        (ContractStatus::Accepted, ContractStatus::Active)
        | (ContractStatus::Accepted, ContractStatus::Blocked)
        | (ContractStatus::Active, ContractStatus::Blocked)
        | (ContractStatus::Blocked, ContractStatus::Active)
        | (ContractStatus::Completed, ContractStatus::Active)
        | (ContractStatus::Active, ContractStatus::Completed) => actor_is_assignee,
        (_, ContractStatus::Abandoned) => actor_is_assignee && from != ContractStatus::Verified,
        (_, ContractStatus::Cancelled) => {
            (actor_is_creator || actor_is_admin) && from != ContractStatus::Verified
        }
        (_, ContractStatus::Superseded) => {
            (actor_is_creator || actor_is_admin) && options.superseded_by.is_some()
        }
        _ => false,
    };
    if !allowed {
        bail!(
            "transition {} -> {} is not permitted for this participant",
            from.as_str(),
            target.as_str()
        );
    }

    if target == ContractStatus::Completed
        && state.config.policy.evidence_required
        && contract.completion.evidence.is_empty()
    {
        bail!("completed requires evidence; add it with `rtgit contract evidence <id> ...`");
    }
    if target == ContractStatus::Completed
        && (state.config.policy.require_test_evidence || contract.constraints.require_test_evidence)
        && !contract.completion.evidence.iter().any(|evidence| {
            matches!(
                evidence,
                Evidence::Check {
                    result: CheckResult::Pass,
                    ..
                }
            )
        })
    {
        bail!(
            "policy requires a passing test/check evidence entry before completed; \
             add one with `rtgit contract evidence <id> --name <name> --command <cmd> --result pass`"
        );
    }

    if target == ContractStatus::Superseded {
        let successor = options
            .superseded_by
            .as_ref()
            .context("superseded requires --superseded-by")?;
        if !validate::is_prefixed_ulid(successor, "ctr_") {
            bail!("--superseded-by must be ctr_<ULID>");
        }
        contract.superseded_by = Some(successor.clone());
    }

    contract.status = target;

    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }

    let oid = write_contract_and_commit(
        root,
        &contract,
        Some(&previous_bytes),
        &format!(
            "rtgit: transition {} {} -> {}",
            contract.contract_id,
            from.as_str(),
            target.as_str()
        ),
        !options.no_sign,
    )?;
    println!(
        "{} -> {} for {} ({})",
        from.as_str(),
        target.as_str(),
        contract.contract_id,
        short_oid(&oid)
    );
    if options.push {
        push_to_gate(root, &oid)?;
    } else if target == ContractStatus::Completed {
        eprintln!(
            "warning: completion is local only; push gate main or rerun with --push \
             so other participants can see it"
        );
    }
    announce_contract(root, state, actor, &contract, &oid, !options.no_sign);
    Ok(())
}

fn push_to_gate(root: &Path, expected_oid: &str) -> Result<()> {
    let branch = git::current_branch(root).unwrap_or_else(|| "main".to_string());
    let remote = push_remote(root)?;
    let refspec = format!("HEAD:refs/heads/{branch}");
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["push", &remote, &refspec])
        .output()
        .context("running git push")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "gate push failed; completion is NOT published.\n\
             Recovery:\n  git fetch {remote}\n  git rebase --gpg-sign {remote}/main\n  \
             git push {remote} {branch}\n\n{stderr}"
        );
    }
    let check = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-remote", &remote, &format!("refs/heads/{branch}")])
        .output()
        .context("verifying gate ref")?;
    if !check.status.success() {
        bail!(
            "gate push succeeded but the remote ref could not be verified:\n{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    let remote_oid = String::from_utf8_lossy(&check.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    if remote_oid != expected_oid {
        bail!(
            "gate ref for {branch} is {remote_oid}, expected {expected_oid}; \
             another participant may have pushed. Fetch and reconcile."
        );
    }
    println!("Pushed {branch} to {remote} ({})", short_oid(expected_oid));
    Ok(())
}

fn push_remote(root: &Path) -> Result<String> {
    let configured = State::load(root)
        .ok()
        .and_then(|state| state.config.gate_remote);
    for candidate in [
        configured,
        Some("origin".to_string()),
        Some("gate".to_string()),
    ]
    .into_iter()
    .flatten()
    {
        let exists = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["remote", "get-url", &candidate])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if exists {
            return Ok(candidate);
        }
    }
    bail!("no push remote found; add origin or set gate_remote in .rtgit/config.json")
}

pub fn evidence(root: &Path, state: &State, options: EvidenceOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let (mut contract, previous_bytes) = load_contract(root, &options.contract_id)?;
    if !is_assignee(&contract, actor) && !has_cap(actor, "contract.admin") {
        bail!("only an assignee or contract.admin may add evidence");
    }
    if matches!(
        contract.status,
        ContractStatus::Rejected
            | ContractStatus::Cancelled
            | ContractStatus::Abandoned
            | ContractStatus::Superseded
    ) {
        bail!("contract is closed ({})", contract.status.as_str());
    }

    let result = match options.result.as_str() {
        "pass" => CheckResult::Pass,
        "fail" => CheckResult::Fail,
        other => bail!("--result must be pass or fail, not {other}"),
    };
    let at = match options.at {
        Some(at) => {
            if OffsetDateTime::parse(&at, &Rfc3339).is_err() {
                bail!("--at must be an RFC3339 timestamp");
            }
            at
        }
        None => OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .context("formatting the current timestamp")?,
    };
    let commit = match options.commit {
        Some(commit) => {
            if !git::commit_exists(root, &commit) {
                bail!("commit {commit} does not exist");
            }
            Some(commit)
        }
        None => git::head_oid(root),
    };

    let was_ready = completion_ready(&contract, state);
    contract.completion.evidence.push(Evidence::Check {
        name: options.name,
        command: options.command,
        result,
        at,
        commit,
        summary: options.summary,
    });
    let now_ready = completion_ready(&contract, state);
    let closeout_nudge = contract.status == ContractStatus::Active && !was_ready && now_ready;
    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }
    let oid = write_contract_and_commit(
        root,
        &contract,
        Some(&previous_bytes),
        &format!("rtgit: add evidence to contract {}", contract.contract_id),
        !options.no_sign,
    )?;
    println!(
        "Added {} evidence to {} ({})",
        match result {
            CheckResult::Pass => "passing",
            CheckResult::Fail => "failing",
        },
        contract.contract_id,
        short_oid(&oid)
    );
    announce_contract(root, state, actor, &contract, &oid, !options.no_sign);
    if closeout_nudge {
        let message = format!(
            "Evidence now satisfies completion for {}. Run `rtgit contract transition \
             {} completed --push` and push gate main.",
            contract.contract_id, contract.contract_id
        );
        for assignee in &contract.assignees {
            if let Err(error) = crate::announce::publish_negotiation(
                root,
                state,
                crate::announce::NegotiationOptions {
                    contract_id: contract.contract_id.clone(),
                    to: Some(assignee.clone()),
                    message: message.clone(),
                    proposal_commit: None,
                    relay: None,
                    as_participant: Some(actor.participant_id.clone()),
                },
            ) {
                eprintln!("warning: could not send close-out nudge: {error:#}");
            }
        }
    }
    Ok(())
}

fn completion_ready(contract: &Contract, state: &State) -> bool {
    if state.config.policy.evidence_required && contract.completion.evidence.is_empty() {
        return false;
    }
    if (state.config.policy.require_test_evidence || contract.constraints.require_test_evidence)
        && !contract.completion.evidence.iter().any(|evidence| {
            matches!(
                evidence,
                Evidence::Check {
                    result: CheckResult::Pass,
                    ..
                }
            )
        })
    {
        return false;
    }
    true
}

pub fn verify(root: &Path, state: &State, options: VerifyOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let (mut contract, previous_bytes) = load_contract(root, &options.contract_id)?;
    if contract.status != ContractStatus::Completed {
        bail!(
            "only completed contracts can be verified (status is {})",
            contract.status.as_str()
        );
    }

    let method = match options.method.as_str() {
        "review" => VerificationMethod::Review,
        "automated" => VerificationMethod::Automated,
        "self" => VerificationMethod::SelfVerify,
        other => {
            bail!("unknown verification method '{other}'; expected review, automated, or self")
        }
    };
    let actor_is_assignee = is_assignee(&contract, actor);
    match method {
        VerificationMethod::SelfVerify => {
            if !(state.config.policy.self_verify
                && actor.trust == Trust::Trusted
                && actor_is_assignee)
            {
                bail!(
                    "self verification requires policy.self_verify, a trusted participant, and an assignee"
                );
            }
        }
        _ => {
            if !has_cap(actor, "contract.verify") {
                bail!("participant {} lacks contract.verify", actor.participant_id);
            }
        }
    }

    if let Some(completer) = crate::audit::last_completer(root, &contract.contract_id)
        && completer == actor.participant_id
        && !(state.config.policy.self_verify && actor.trust == Trust::Trusted)
    {
        bail!(
            "participant {} completed this contract and policy.self_verify is not permitted",
            actor.participant_id
        );
    }

    let relative = contract_relative(&contract.contract_id);
    if !git::is_clean_path(root, &relative) {
        bail!("commit or stash changes to the contract before verifying");
    }

    let verified_commit = match options.commit {
        Some(commit) => {
            if !validate::is_commit_oid(&commit) {
                bail!("--commit must be a full commit id");
            }
            if git::is_ancestor(root, &commit, "HEAD") != Some(true) {
                bail!("--commit is not an ancestor of HEAD");
            }
            if git::show(root, &commit, &relative).is_none() {
                bail!("the contract does not exist at --commit");
            }
            commit
        }
        None => git::last_commit_for_path(root, &relative).with_context(|| {
            format!(
                "contract {} has no committed revision",
                contract.contract_id
            )
        })?,
    };

    contract.status = ContractStatus::Verified;
    contract.verification = Some(Verification {
        verified_commit,
        verified_by: actor.participant_id.clone(),
        method,
    });

    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }

    let oid = write_contract_and_commit(
        root,
        &contract,
        Some(&previous_bytes),
        &format!("rtgit: verify {}", contract.contract_id),
        !options.no_sign,
    )?;
    println!("Verified {} ({})", contract.contract_id, short_oid(&oid));
    Ok(())
}

pub(crate) fn resolve_actor<'a>(
    state: &'a State,
    root: &Path,
    explicit: Option<&str>,
) -> Result<&'a Participant> {
    if let Some(participant_id) = explicit {
        let participant = state
            .registry
            .participants
            .iter()
            .find(|participant| participant.participant_id == participant_id)
            .with_context(|| format!("participant {participant_id} is not enrolled"))?;
        ensure_active(participant)?;
        return Ok(participant);
    }

    if let Some(value) = git::config_get(root, "user.signingkey")
        && let Ok(fingerprint) = keys::signing_fingerprint(value.trim())
        && let Some(participant) = state.registry.participants.iter().find(|participant| {
            participant.status == RegistryStatus::Active
                && participant.confirmed
                && participant
                    .keys
                    .iter()
                    .any(|key| keys::fingerprint_eq(&key.fingerprint, &fingerprint))
        })
    {
        return Ok(participant);
    }

    bail!(
        "could not identify the acting participant from git user.signingkey; pass --as <participant_id>"
    )
}

fn ensure_active(participant: &Participant) -> Result<()> {
    if participant.status != RegistryStatus::Active {
        bail!("participant {} is revoked", participant.participant_id);
    }
    if !participant.confirmed {
        bail!(
            "participant {} is not confirmed",
            participant.participant_id
        );
    }
    Ok(())
}

fn default_session_expiry() -> String {
    (OffsetDateTime::now_utc() + time::Duration::hours(12))
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn announce_contract(
    root: &Path,
    state: &State,
    actor: &Participant,
    contract: &Contract,
    oid: &str,
    enabled: bool,
) {
    if !enabled {
        return;
    }
    let Some(relay) = crate::announce::configured_relay(state, None) else {
        return;
    };
    if let Err(error) = crate::announce::publish_contract(root, state, actor, contract, oid, &relay)
    {
        eprintln!("warning: contract committed but the relay announcement failed: {error:#}");
    }
}

pub(crate) fn ensure_signing_actor(root: &Path, actor: &Participant) -> Result<()> {
    let value = git::config_get(root, "user.signingkey").context(
        "no git user.signingkey is configured; configure SSH or GPG commit signing or pass --no-sign",
    )?;
    let fingerprint = keys::signing_fingerprint(value.trim())
        .context("resolving the configured git signing key")?;
    if !actor
        .keys
        .iter()
        .any(|key| keys::fingerprint_eq(&key.fingerprint, &fingerprint))
    {
        bail!(
            "the git signing key ({fingerprint}) is not pinned to participant {}",
            actor.participant_id
        );
    }
    Ok(())
}

pub(crate) fn has_cap(participant: &Participant, capability: &str) -> bool {
    participant
        .capabilities
        .iter()
        .any(|candidate| candidate == capability)
}

fn is_assignee(contract: &Contract, participant: &Participant) -> bool {
    contract
        .assignees
        .iter()
        .any(|assignee| assignee == &participant.participant_id)
}

fn requires_reacceptance(previous: &Contract, updated: &Contract) -> bool {
    if previous.assignees != updated.assignees {
        return true;
    }
    for claim in updated
        .scope
        .claims
        .iter()
        .filter(|claim| claim.mode != ClaimMode::Observe)
    {
        match previous
            .scope
            .claims
            .iter()
            .find(|old_claim| old_claim.claim_id == claim.claim_id)
        {
            None => return true,
            Some(old_claim) => {
                if old_claim.mode != claim.mode || old_claim.resource != claim.resource {
                    return true;
                }
            }
        }
    }
    false
}

fn parse_claim(spec: &str, purpose: &str) -> Result<Claim> {
    let mut parts = spec.splitn(3, ':');
    let mode = parts.next().context("claim must be mode:type:value")?;
    let kind = parts.next().context("claim must be mode:type:value")?;
    let value = parts.next().context("claim must be mode:type:value")?;
    if value.is_empty() {
        bail!("claim '{spec}' has an empty value");
    }

    let mode = match mode {
        "exclusive" => ClaimMode::Exclusive,
        "shared" => ClaimMode::Shared,
        "observe" => ClaimMode::Observe,
        other => bail!("unknown claim mode '{other}'; expected exclusive, shared, or observe"),
    };

    let resource = match kind {
        "file" => {
            matching::validate_path(value).map_err(|error| anyhow::anyhow!(error))?;
            Resource::File {
                path: value.to_string(),
            }
        }
        "directory" => {
            matching::validate_path(value).map_err(|error| anyhow::anyhow!(error))?;
            Resource::Directory {
                path: value.to_string(),
            }
        }
        "file_glob" => {
            matching::validate_glob(value).map_err(|error| anyhow::anyhow!(error))?;
            Resource::FileGlob {
                pattern: value.to_string(),
            }
        }
        "symbol" => Resource::Symbol {
            name: value.to_string(),
        },
        "module" => Resource::Module {
            name: value.to_string(),
        },
        "interface" => Resource::Interface {
            name: value.to_string(),
        },
        "custom" => Resource::Custom {
            name: value.to_string(),
        },
        other => bail!(
            "unknown resource type '{other}'; expected file, directory, file_glob, symbol, module, interface, or custom"
        ),
    };

    Ok(Claim {
        claim_id: format!("clm_{}", ulid::Ulid::new()),
        resource,
        mode,
        purpose: purpose.to_string(),
    })
}

fn parse_status(value: &str) -> Result<ContractStatus> {
    match value {
        "proposed" => Ok(ContractStatus::Proposed),
        "accepted" => Ok(ContractStatus::Accepted),
        "active" => Ok(ContractStatus::Active),
        "blocked" => Ok(ContractStatus::Blocked),
        "completed" => Ok(ContractStatus::Completed),
        "verified" => Ok(ContractStatus::Verified),
        "rejected" => Ok(ContractStatus::Rejected),
        "cancelled" => Ok(ContractStatus::Cancelled),
        "abandoned" => Ok(ContractStatus::Abandoned),
        "superseded" => Ok(ContractStatus::Superseded),
        other => bail!("unknown status '{other}'"),
    }
}

fn load_contract(root: &Path, contract_id: &str) -> Result<(Contract, Vec<u8>)> {
    if !validate::is_prefixed_ulid(contract_id, "ctr_") {
        bail!("contract id must be ctr_<ULID>");
    }
    let path = root.join(contract_relative(contract_id));
    let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let contract: Contract =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    if contract.contract_id != contract_id {
        bail!("file name does not match contract_id {contract_id}");
    }
    Ok((contract, bytes))
}

fn contract_relative(contract_id: &str) -> String {
    format!(".rtgit/contracts/{contract_id}.json")
}

fn write_contract_and_commit(
    root: &Path,
    contract: &Contract,
    previous: Option<&[u8]>,
    message: &str,
    sign: bool,
) -> Result<String> {
    let relative = contract_relative(&contract.contract_id);
    let mut text = serde_json::to_string_pretty(contract)?;
    text.push('\n');
    write_and_commit_file(root, &relative, text.as_bytes(), previous, message, sign)
}

pub(crate) fn write_and_commit_file(
    root: &Path,
    relative: &str,
    bytes: &[u8],
    previous: Option<&[u8]>,
    message: &str,
    sign: bool,
) -> Result<String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let existed = path.exists();
    fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;

    let state = match State::load(root) {
        Ok(state) => state,
        Err(error) => {
            restore(&path, existed, previous);
            return Err(error);
        }
    };
    let report = validate::validate(&state);
    if report.has_errors() {
        let messages: Vec<String> = report
            .issues
            .iter()
            .filter(|issue| issue.level == validate::Level::Error)
            .map(|issue| format!("{}: {}", issue.file, issue.message))
            .collect();
        restore(&path, existed, previous);
        bail!("refusing to commit invalid state:\n{}", messages.join("\n"));
    }

    let add = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["add", "--", relative])
        .output()
        .context("running git add")?;
    if !add.status.success() {
        restore(&path, existed, previous);
        bail!("git add failed:\n{}", String::from_utf8_lossy(&add.stderr));
    }

    if !sign {
        eprintln!("warning: committing without a signature; the revision is non-conforming");
    }
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .arg("commit")
        .arg("-m")
        .arg(message);
    if sign {
        command.arg("-S");
    }
    command.arg("--").arg(relative);
    let output = command.output().context("running git commit")?;
    if !output.status.success() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["reset", "-q", "--", relative])
            .output();
        restore(&path, existed, previous);
        bail!(
            "git commit failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    git::head_oid(root).context("reading HEAD after commit")
}

fn restore(path: &Path, existed: bool, previous: Option<&[u8]>) {
    if existed {
        if let Some(bytes) = previous {
            let _ = fs::write(path, bytes);
        }
    } else {
        let _ = fs::remove_file(path);
    }
}

fn claim_mode_name(mode: ClaimMode) -> &'static str {
    match mode {
        ClaimMode::Exclusive => "exclusive",
        ClaimMode::Shared => "shared",
        ClaimMode::Observe => "observe",
    }
}

pub(crate) fn short_oid(oid: &str) -> &str {
    &oid[..oid.len().min(12)]
}
