use crate::git;
use crate::keys;
use crate::model::*;
use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
pub struct AuditReport {
    pub commits_checked: usize,
    pub violations: Vec<Violation>,
}

#[derive(Debug, Serialize)]
pub struct Violation {
    pub commit: String,
    pub file: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

pub fn run(root: &Path) -> Result<AuditReport> {
    audit_commits(root, git::rev_list_first_parent(root))
}

pub fn run_range(root: &Path, base: Option<&str>, head: &str) -> Result<AuditReport> {
    let range = match base {
        Some(base) if !base.is_empty() => format!("{base}..{head}"),
        _ => head.to_string(),
    };
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-list", "--no-merges", &range])
        .output()
        .context("running git rev-list")?;
    if !output.status.success() {
        anyhow::bail!(
            "bad revision range {range}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let commits = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    audit_commits(root, commits)
}

fn audit_commits(root: &Path, commits: Vec<String>) -> Result<AuditReport> {
    let mut violations = Vec::new();
    let mut checked = 0usize;
    let mut completers: HashMap<String, String> = HashMap::new();

    for commit in commits {
        let changed = git::changed_paths(root, &commit);
        let rt_paths: Vec<&String> = changed
            .iter()
            .filter(|path| path.starts_with(".rtgit/"))
            .collect();
        if rt_paths.is_empty() {
            continue;
        }
        checked += 1;

        let registry = match git::show(root, &commit, ".rtgit/registry.json") {
            Some(bytes) => match serde_json::from_slice::<Registry>(&bytes) {
                Ok(registry) => registry,
                Err(error) => {
                    push(
                        &mut violations,
                        &commit,
                        None,
                        format!("registry is not valid JSON: {error}"),
                    );
                    continue;
                }
            },
            None => {
                push(
                    &mut violations,
                    &commit,
                    None,
                    "commit touches .rtgit but has no registry".into(),
                );
                continue;
            }
        };
        let policy = git::show(root, &commit, ".rtgit/config.json")
            .and_then(|bytes| serde_json::from_slice::<Config>(&bytes).ok())
            .map(|config| config.policy)
            .unwrap_or_default();

        let old_registry = git::show(root, &format!("{commit}^"), ".rtgit/registry.json")
            .and_then(|bytes| serde_json::from_slice::<Registry>(&bytes).ok());
        let join_policy: Option<JoinPolicy> = git::show(root, &commit, ".rtgit/join-policy.json")
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());

        let allowed = write_allowed_signers(&registry)?;
        let signature = git::signature_info(root, &commit, &allowed);
        let _ = fs::remove_file(&allowed);

        let (signature_status, principal, fingerprint) = match signature {
            Some(info) => info,
            None => {
                push(
                    &mut violations,
                    &commit,
                    None,
                    "could not inspect the commit signature".into(),
                );
                continue;
            }
        };

        if signature_status != 'G' {
            push(
                &mut violations,
                &commit,
                None,
                signature_problem(signature_status).into(),
            );
        }

        if is_root_commit(root, &commit) {
            let signer = registry.participants.iter().find(|participant| {
                participant.status == RegistryStatus::Active
                    && (participant.participant_id == principal
                        || (!fingerprint.is_empty()
                            && participant
                                .keys
                                .iter()
                                .any(|key| keys::fingerprint_eq(&key.fingerprint, &fingerprint))))
            });
            if let Some(signer) = signer
                && !signer.confirmed
            {
                push_rule(
                    &mut violations,
                    &commit,
                    Some(".rtgit/registry.json".into()),
                    format!(
                        "root enrollment must use confirmed:true (participant {} is \
                         confirmed:false); two-step enrollment applies only after a \
                         baseline registry exists. Fix: set confirmed:true on the owner \
                         in the root commit",
                        signer.participant_id
                    ),
                    Some("enrollment.root-confirmed"),
                );
                continue;
            }
        }

        let actor = match actor_at(&registry, &principal, &fingerprint) {
            Some(actor) => actor,
            None => {
                if let Some(candidate) = self_enrolled_actor(
                    &registry,
                    old_registry.as_ref(),
                    &principal,
                    &fingerprint,
                    join_policy.as_ref(),
                ) {
                    candidate
                } else {
                    if matches!(signature_status, 'G' | 'U') {
                        push(
                            &mut violations,
                            &commit,
                            None,
                            "signer is not an active, confirmed participant".into(),
                        );
                    }
                    continue;
                }
            }
        };

        if rt_paths
            .iter()
            .any(|path| path.as_str() == ".rtgit/registry.json")
            && let Some(old_reg) = old_registry.as_ref()
        {
            audit_registry(
                &commit,
                &registry,
                old_reg,
                &principal,
                &fingerprint,
                join_policy.as_ref(),
                &mut violations,
            );
        }

        if rt_paths
            .iter()
            .any(|path| path.as_str() == ".rtgit/project-map.json")
        {
            audit_project_map(root, &commit, actor, &mut violations);
        }

        for path in rt_paths
            .iter()
            .filter(|path| path.starts_with(".rtgit/contracts/") && path.ends_with(".json"))
        {
            let Some(new_contract) = contract_at(root, &commit, path) else {
                push(
                    &mut violations,
                    &commit,
                    Some((*path).clone()),
                    "contract cannot be parsed".into(),
                );
                continue;
            };
            let old_contract = contract_at(root, &format!("{commit}^"), path);
            audit_contract(
                root,
                &commit,
                path,
                &new_contract,
                old_contract.as_ref(),
                actor,
                &policy,
                &mut completers,
                &mut violations,
            );
        }
    }

    Ok(AuditReport {
        commits_checked: checked,
        violations,
    })
}

#[allow(clippy::too_many_arguments)]
fn audit_contract(
    root: &Path,
    commit: &str,
    path: &str,
    new: &Contract,
    old: Option<&Contract>,
    actor: &Participant,
    policy: &Policy,
    completers: &mut HashMap<String, String>,
    violations: &mut Vec<Violation>,
) {
    let file = Some(path.to_string());
    let Some(old) = old else {
        check_creation(commit, new, actor, policy, &file, violations);
        return;
    };

    if matches!(
        old.status,
        ContractStatus::Rejected
            | ContractStatus::Cancelled
            | ContractStatus::Abandoned
            | ContractStatus::Superseded
    ) {
        push(
            violations,
            commit,
            file,
            format!(
                "contract is closed ({}) and cannot be modified",
                old.status.as_str()
            ),
        );
        return;
    }

    if old.created_by != new.created_by {
        push(
            violations,
            commit,
            file.clone(),
            "created_by changed".into(),
        );
    }

    let reacceptance = requires_reacceptance(old, new);
    if reacceptance {
        let can = can_reaccept(actor, old, policy);
        let allowed = new.status == ContractStatus::Proposed
            || (matches!(
                new.status,
                ContractStatus::Accepted | ContractStatus::Active
            ) && can);
        if !allowed {
            push(
                violations,
                commit,
                file,
                "assignees or exclusive/shared claims changed without re-acceptance".into(),
            );
        }
        return;
    }

    if old.status == new.status {
        if old.verification != new.verification {
            push(
                violations,
                commit,
                file.clone(),
                "verification changed without a status transition".into(),
            );
        }
        return;
    }

    if new.status == ContractStatus::Verified {
        if old.status != ContractStatus::Completed {
            push(
                violations,
                commit,
                file.clone(),
                format!(
                    "unauthorized transition {} -> verified",
                    old.status.as_str()
                ),
            );
        }
        check_verified(
            root, commit, path, new, actor, policy, completers, &file, violations,
        );
        return;
    }

    if !transition_allowed(old.status, new.status, old, actor, policy) {
        push(
            violations,
            commit,
            file.clone(),
            format!(
                "unauthorized transition {} -> {}",
                old.status.as_str(),
                new.status.as_str()
            ),
        );
        return;
    }

    if new.status == ContractStatus::Completed {
        if policy.evidence_required && new.completion.evidence.is_empty() {
            push(
                violations,
                commit,
                file.clone(),
                "completed without evidence under evidence_required policy".into(),
            );
        }
        completers.insert(new.contract_id.clone(), actor.participant_id.clone());
    }
}

fn check_creation(
    commit: &str,
    new: &Contract,
    actor: &Participant,
    policy: &Policy,
    file: &Option<String>,
    violations: &mut Vec<Violation>,
) {
    if new.created_by != actor.participant_id {
        push(
            violations,
            commit,
            file.clone(),
            "created_by is not the commit signer".into(),
        );
    }
    if !has_cap(actor, "contract.create") {
        push(
            violations,
            commit,
            file.clone(),
            "creator lacks contract.create".into(),
        );
    }
    if new
        .scope
        .claims
        .iter()
        .any(|claim| claim.mode != ClaimMode::Observe)
        && !has_cap(actor, "code.write")
    {
        push(
            violations,
            commit,
            file.clone(),
            "creator lacks code.write for exclusive/shared claims".into(),
        );
    }
    match new.status {
        ContractStatus::Proposed => {}
        ContractStatus::Active => {
            if actor.kind != ParticipantType::Human
                && !(policy.self_accept && actor.trust == Trust::Trusted)
            {
                push(
                    violations,
                    commit,
                    file.clone(),
                    "created active without self_accept and trust".into(),
                );
            }
        }
        other => push(
            violations,
            commit,
            file.clone(),
            format!("contract created with status {}", other.as_str()),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn check_verified(
    root: &Path,
    commit: &str,
    path: &str,
    new: &Contract,
    actor: &Participant,
    policy: &Policy,
    completers: &HashMap<String, String>,
    file: &Option<String>,
    violations: &mut Vec<Violation>,
) {
    let Some(verification) = &new.verification else {
        push(
            violations,
            commit,
            file.clone(),
            "verified without a verification object".into(),
        );
        return;
    };
    if verification.verified_by != actor.participant_id {
        push(
            violations,
            commit,
            file.clone(),
            "verification signer does not match verified_by".into(),
        );
    }
    let authorized = match verification.method {
        VerificationMethod::SelfVerify => {
            policy.self_verify
                && actor.trust == Trust::Trusted
                && new.assignees.contains(&actor.participant_id)
        }
        _ => has_cap(actor, "contract.verify"),
    };
    if !authorized {
        push(
            violations,
            commit,
            file.clone(),
            "verifier is not authorized".into(),
        );
    }
    if let Some(completer) = completers.get(&new.contract_id)
        && completer == &actor.participant_id
        && !(policy.self_verify && actor.trust == Trust::Trusted)
    {
        push(
            violations,
            commit,
            file.clone(),
            "verifier is the completer and self_verify is not permitted".into(),
        );
    }
    if git::is_ancestor(root, &verification.verified_commit, commit) != Some(true) {
        push(
            violations,
            commit,
            file.clone(),
            "verified_commit is not an ancestor of the verification commit".into(),
        );
    } else if git::show(root, &verification.verified_commit, path).is_none() {
        push(
            violations,
            commit,
            file.clone(),
            "contract does not exist at verified_commit".into(),
        );
    }
}

fn transition_allowed(
    from: ContractStatus,
    to: ContractStatus,
    contract: &Contract,
    actor: &Participant,
    policy: &Policy,
) -> bool {
    let assignee = contract.assignees.contains(&actor.participant_id);
    let creator = contract.created_by == actor.participant_id;
    let admin = has_cap(actor, "contract.admin");
    let can_accept = has_cap(actor, "contract.accept")
        || (creator && policy.self_accept && actor.trust == Trust::Trusted);
    match (from, to) {
        (ContractStatus::Proposed, ContractStatus::Accepted) => can_accept,
        (ContractStatus::Proposed, ContractStatus::Rejected) => has_cap(actor, "contract.accept"),
        (ContractStatus::Completed, ContractStatus::Rejected) => has_cap(actor, "contract.verify"),
        (ContractStatus::Accepted, ContractStatus::Active)
        | (ContractStatus::Accepted, ContractStatus::Blocked)
        | (ContractStatus::Active, ContractStatus::Blocked)
        | (ContractStatus::Blocked, ContractStatus::Active)
        | (ContractStatus::Completed, ContractStatus::Active)
        | (ContractStatus::Active, ContractStatus::Completed) => assignee,
        (_, ContractStatus::Abandoned) => assignee && from != ContractStatus::Verified,
        (_, ContractStatus::Cancelled) => (creator || admin) && from != ContractStatus::Verified,
        (_, ContractStatus::Superseded) => (creator || admin) && contract.superseded_by.is_some(),
        _ => false,
    }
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

fn can_reaccept(actor: &Participant, contract: &Contract, policy: &Policy) -> bool {
    has_cap(actor, "contract.accept")
        || (contract.created_by == actor.participant_id
            && policy.self_accept
            && actor.trust == Trust::Trusted)
}

fn has_cap(participant: &Participant, capability: &str) -> bool {
    participant
        .capabilities
        .iter()
        .any(|candidate| candidate == capability)
}

fn actor_at<'a>(
    registry: &'a Registry,
    principal: &str,
    fingerprint: &str,
) -> Option<&'a Participant> {
    if !principal.is_empty()
        && let Some(participant) = registry.participants.iter().find(|participant| {
            participant.participant_id == principal
                && participant.status == RegistryStatus::Active
                && participant.confirmed
        })
        && (fingerprint.is_empty()
            || participant
                .keys
                .iter()
                .any(|key| keys::fingerprint_eq(&key.fingerprint, fingerprint)))
    {
        return Some(participant);
    }
    if !fingerprint.is_empty() {
        return registry.participants.iter().find(|participant| {
            participant.status == RegistryStatus::Active
                && participant.confirmed
                && participant
                    .keys
                    .iter()
                    .any(|key| keys::fingerprint_eq(&key.fingerprint, fingerprint))
        });
    }
    None
}

pub(crate) fn write_allowed_signers(registry: &Registry) -> Result<PathBuf> {
    let mut text = String::new();
    for participant in &registry.participants {
        if participant.status != RegistryStatus::Active {
            continue;
        }
        for key in &participant.keys {
            if key.algorithm == KeyAlgorithm::Ssh {
                text.push_str(&participant.participant_id);
                text.push(' ');
                text.push_str(key.key.trim());
                text.push('\n');
            }
        }
    }
    let path = std::env::temp_dir().join(format!("rtgit-allowed-{}.txt", ulid::Ulid::new()));
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

fn contract_at(root: &Path, revision: &str, path: &str) -> Option<Contract> {
    git::show(root, revision, path).and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn is_root_commit(root: &Path, commit: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-list", "--parents", "-n", "1", commit])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .count()
                == 1
        })
        .unwrap_or(false)
}

fn signature_problem(status: char) -> &'static str {
    match status {
        'U' => "signed, but the key is not trusted by the registry at this commit",
        'B' => "signature is bad",
        'E' => "signature cannot be checked",
        'X' => "signature expired",
        'Y' => "signature made by an expired key",
        'R' => "signature made by a revoked key",
        _ => "commit is not signed",
    }
}

fn push(violations: &mut Vec<Violation>, commit: &str, file: Option<String>, message: String) {
    push_rule(violations, commit, file, message, None);
}

fn push_rule(
    violations: &mut Vec<Violation>,
    commit: &str,
    file: Option<String>,
    message: String,
    rule: Option<&str>,
) {
    violations.push(Violation {
        commit: commit.to_string(),
        file,
        message,
        rule: rule.map(str::to_string),
    });
}

pub fn last_completer(root: &Path, contract_id: &str) -> Option<String> {
    let path = format!(".rtgit/contracts/{contract_id}.json");
    let commits = git::rev_list_first_parent(root);
    let mut completer = None;
    for commit in commits {
        let changed = git::changed_paths(root, &commit);
        if !changed.iter().any(|p| p == &path) {
            continue;
        }
        let Some(new) = contract_at(root, &commit, &path) else {
            continue;
        };
        let old = contract_at(root, &format!("{commit}^"), &path);
        if new.status == ContractStatus::Completed
            && old.as_ref().map(|c| c.status) != Some(ContractStatus::Completed)
            && let Some(registry_bytes) = git::show(root, &commit, ".rtgit/registry.json")
            && let Ok(registry) = serde_json::from_slice::<Registry>(&registry_bytes)
            && let Ok(allowed) = write_allowed_signers(&registry)
        {
            let sig = git::signature_info(root, &commit, &allowed);
            let _ = fs::remove_file(&allowed);
            if let Some((status, principal, fingerprint)) = sig
                && status == 'G'
                && let Some(actor) = actor_at(&registry, &principal, &fingerprint)
            {
                completer = Some(actor.participant_id.clone());
            }
        }
    }
    completer
}

pub fn has_valid_verification_history(root: &Path, contract_id: &str) -> bool {
    let Ok(report) = run(root) else {
        return false;
    };
    let path = format!(".rtgit/contracts/{contract_id}.json");
    let verify_commit = git::last_commit_for_path(root, &path);
    !report.violations.iter().any(|v| {
        v.file.as_deref() == Some(path.as_str())
            || (v.file.is_none() && verify_commit.as_deref() == Some(v.commit.as_str()))
    })
}

#[derive(serde::Deserialize)]
struct JoinPolicy {
    #[serde(default)]
    agent_self_enroll: bool,
    #[serde(default)]
    allowed_types: Vec<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    trust: Option<Trust>,
}

impl JoinPolicy {
    fn allows(&self, participant: &Participant, principal: &str, fingerprint: &str) -> bool {
        if !self.agent_self_enroll {
            return false;
        }
        let kind = match participant.kind {
            ParticipantType::Human => "human",
            ParticipantType::Ai => "ai",
            ParticipantType::Automation => "automation",
        };
        if !self.allowed_types.iter().any(|allowed| allowed == kind) {
            return false;
        }
        if !participant
            .capabilities
            .iter()
            .all(|capability| self.capabilities.contains(capability))
        {
            return false;
        }
        if self.trust.as_ref() != Some(&participant.trust) {
            return false;
        }
        let key_match = !fingerprint.is_empty()
            && participant
                .keys
                .iter()
                .any(|key| keys::fingerprint_eq(&key.fingerprint, fingerprint));
        let principal_match = principal.is_empty() || principal == participant.participant_id;
        key_match && principal_match
    }
}

fn self_enrolled_actor<'a>(
    registry: &'a Registry,
    old_registry: Option<&Registry>,
    principal: &str,
    fingerprint: &str,
    policy: Option<&JoinPolicy>,
) -> Option<&'a Participant> {
    let policy = policy?;
    let old = old_registry?;
    registry.participants.iter().find(|participant| {
        participant.status == RegistryStatus::Active
            && !old
                .participants
                .iter()
                .any(|old| old.participant_id == participant.participant_id)
            && policy.allows(participant, principal, fingerprint)
    })
}

fn audit_registry(
    commit: &str,
    new_reg: &Registry,
    old_reg: &Registry,
    principal: &str,
    fingerprint: &str,
    join_policy: Option<&JoinPolicy>,
    violations: &mut Vec<Violation>,
) {
    let file = Some(".rtgit/registry.json".to_string());
    let old_actor = actor_at(old_reg, principal, fingerprint);
    let is_admin = old_actor.is_some_and(|a| has_cap(a, "contract.admin"));

    for new_p in &new_reg.participants {
        let old_p = old_reg
            .participants
            .iter()
            .find(|p| p.participant_id == new_p.participant_id);
        match old_p {
            None => {
                let self_enrolled =
                    join_policy.is_some_and(|policy| policy.allows(new_p, principal, fingerprint));
                if old_actor.is_none() && !self_enrolled {
                    push(
                        violations,
                        commit,
                        file.clone(),
                        format!(
                            "participant {} enrolled by an unconfirmed or unknown signer",
                            new_p.participant_id
                        ),
                    );
                }
                if new_p.confirmed {
                    push_rule(
                        violations,
                        commit,
                        file.clone(),
                        format!(
                            "newly enrolled participant {} must start with confirmed:false, \
                             then a second commit signed by its pinned key flips it to true",
                            new_p.participant_id
                        ),
                        Some("enrollment.two-step"),
                    );
                }
            }
            Some(old_p) => {
                let keys_changed =
                    old_p.keys.len() != new_p.keys.len()
                        || old_p.keys.iter().zip(&new_p.keys).any(|(a, b)| {
                            a.fingerprint != b.fingerprint || a.algorithm != b.algorithm
                        });
                if keys_changed {
                    let is_self =
                        old_actor.is_some_and(|a| a.participant_id == new_p.participant_id);
                    if !(is_self || is_admin) {
                        push(
                            violations,
                            commit,
                            file.clone(),
                            format!(
                                "keys for {} modified without self or contract.admin authorization",
                                new_p.participant_id
                            ),
                        );
                    }
                }
                if !old_p.confirmed && new_p.confirmed {
                    let signed_by_new = old_p.keys.iter().any(|k| {
                        (!principal.is_empty() && old_p.participant_id == principal)
                            || (!fingerprint.is_empty()
                                && keys::fingerprint_eq(&k.fingerprint, fingerprint))
                    });
                    if !(signed_by_new || is_admin) {
                        push(
                            violations,
                            commit,
                            file.clone(),
                            format!(
                                "participant {} confirmed without own pinned key",
                                new_p.participant_id
                            ),
                        );
                    }
                }
                if old_p.status != new_p.status && new_p.status == RegistryStatus::Revoked {
                    let is_self =
                        old_actor.is_some_and(|a| a.participant_id == new_p.participant_id);
                    if !(is_self || is_admin) {
                        push(
                            violations,
                            commit,
                            file.clone(),
                            format!(
                                "participant {} revoked without self or contract.admin authorization",
                                new_p.participant_id
                            ),
                        );
                    }
                }
                if (old_p.capabilities != new_p.capabilities || old_p.trust != new_p.trust)
                    && !is_admin
                {
                    push(
                        violations,
                        commit,
                        file.clone(),
                        format!(
                            "capabilities or trust for {} modified without contract.admin",
                            new_p.participant_id
                        ),
                    );
                }
            }
        }
    }
}

fn audit_project_map(
    root: &Path,
    commit: &str,
    actor: &Participant,
    violations: &mut Vec<Violation>,
) {
    let path = ".rtgit/project-map.json";
    let file = Some(path.to_string());
    let Some(new_map) =
        git::show(root, commit, path).and_then(|b| serde_json::from_slice::<ProjectMap>(&b).ok())
    else {
        push(
            violations,
            commit,
            file,
            "project-map.json cannot be parsed".into(),
        );
        return;
    };
    let old_map = git::show(root, &format!("{commit}^"), path)
        .and_then(|b| serde_json::from_slice::<ProjectMap>(&b).ok());

    for rel in &new_map.relations {
        let old_rel = old_map.as_ref().and_then(|m| {
            m.relations
                .iter()
                .find(|r| r.relation_id == rel.relation_id)
        });
        let status_changed = old_rel.map(|r| r.status) != Some(rel.status);
        if status_changed
            && matches!(
                rel.status,
                RelationStatus::Approved | RelationStatus::Rejected
            )
        {
            if actor.kind != ParticipantType::Human || !has_cap(actor, "map.approve") {
                push(
                    violations,
                    commit,
                    file.clone(),
                    format!(
                        "relation {} approved/rejected by non-human or participant lacking map.approve",
                        rel.relation_id
                    ),
                );
            }
            if rel.status == RelationStatus::Approved
                && rel.approved_by.as_deref() != Some(actor.participant_id.as_str())
            {
                push(
                    violations,
                    commit,
                    file.clone(),
                    format!(
                        "relation {} approved_by does not match commit signer",
                        rel.relation_id
                    ),
                );
            }
        }
    }
}
