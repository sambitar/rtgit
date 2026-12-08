use crate::git;
use crate::matching::{glob_match, path_eq, resource_label, resources_overlap};
use crate::model::*;
use crate::validate::{ContractFile, State};
use anyhow::Result;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::process::Command;

#[derive(Debug, Serialize)]
pub struct CheckReport {
    pub repository_id: String,
    pub contracts: Vec<ContractReport>,
    pub conflicts: Vec<Conflict>,
    pub dependencies: Vec<DependencyReport>,
}

#[derive(Debug, Serialize)]
pub struct ContractReport {
    pub contract_id: String,
    pub stored_status: String,
    pub effective_status: String,
    pub verification_stale: bool,
    pub stale_reason: Option<String>,
    /// True when this contract's last commit is not contained in `gate/main`.
    pub unpushed: bool,
    pub claims: Vec<ClaimReport>,
}

#[derive(Debug, Serialize)]
pub struct ClaimReport {
    pub claim_id: String,
    pub mode: String,
    pub resource: String,
    pub state: String,
    pub orphaned: bool,
}

#[derive(Debug, Serialize)]
pub struct Conflict {
    pub a_contract: String,
    pub a_claim: String,
    pub a_mode: String,
    pub a_resource: String,
    pub b_contract: String,
    pub b_claim: String,
    pub b_mode: String,
    pub b_resource: String,
}

#[derive(Debug, Serialize)]
pub struct DependencyReport {
    pub contract_id: String,
    pub dependency_id: String,
    pub dependency_type: String,
    pub target: String,
    pub state: String,
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepState {
    Unknown,
    Satisfied,
    Unsatisfied,
    Waived,
}

pub fn run(state: &State) -> Result<CheckReport> {
    let case_sensitive = state.config.matching.case_sensitive;
    let live = crate::session::live_participants(&state.root, &state.config);
    let gate_main = gate_main_oid(&state.root);
    let mut effective: HashMap<&str, ContractStatus> = HashMap::new();
    let mut contracts = Vec::new();

    for contract_file in &state.contracts {
        let (mut status, mut stale_reason) = effective_status(state, contract_file);
        if contract_expired(&contract_file.contract) && is_active(status) {
            status = ContractStatus::Abandoned;
            stale_reason = Some("session contract expired".into());
        }
        effective.insert(contract_file.contract.contract_id.as_str(), status);
        let claims = contract_file
            .contract
            .scope
            .claims
            .iter()
            .map(|claim| ClaimReport {
                claim_id: claim.claim_id.clone(),
                mode: mode_name(claim.mode).to_string(),
                resource: resource_label(&claim.resource),
                state: claim_state(status).to_string(),
                orphaned: is_active(status)
                    && !contract_file
                        .contract
                        .assignees
                        .iter()
                        .any(|assignee| live.contains(assignee)),
            })
            .collect();
        let relative = contract_file
            .path
            .strip_prefix(&state.root)
            .unwrap_or(&contract_file.path)
            .to_string_lossy()
            .replace('\\', "/");
        let unpushed = match (
            &gate_main,
            git::last_commit_for_path(&state.root, &relative),
        ) {
            (Some(gate), Some(commit)) => {
                git::is_ancestor(&state.root, &commit, gate) != Some(true)
            }
            _ => false,
        };
        contracts.push(ContractReport {
            contract_id: contract_file.contract.contract_id.clone(),
            stored_status: status_name(contract_file.contract.status).to_string(),
            effective_status: status_name(status).to_string(),
            verification_stale: stale_reason.is_some(),
            stale_reason,
            unpushed,
            claims,
        });
    }

    let mut conflicts = Vec::new();
    for i in 0..state.contracts.len() {
        let a = &state.contracts[i];
        if !is_active(effective[a.contract.contract_id.as_str()]) {
            continue;
        }
        for j in (i + 1)..state.contracts.len() {
            let b = &state.contracts[j];
            if !is_active(effective[b.contract.contract_id.as_str()]) {
                continue;
            }
            for claim_a in &a.contract.scope.claims {
                for claim_b in &b.contract.scope.claims {
                    if !modes_conflict(claim_a.mode, claim_b.mode) {
                        continue;
                    }
                    if resources_overlap(&claim_a.resource, &claim_b.resource, case_sensitive)
                        == Some(true)
                    {
                        conflicts.push(Conflict {
                            a_contract: a.contract.contract_id.clone(),
                            a_claim: claim_a.claim_id.clone(),
                            a_mode: mode_name(claim_a.mode).to_string(),
                            a_resource: resource_label(&claim_a.resource),
                            b_contract: b.contract.contract_id.clone(),
                            b_claim: claim_b.claim_id.clone(),
                            b_mode: mode_name(claim_b.mode).to_string(),
                            b_resource: resource_label(&claim_b.resource),
                        });
                    }
                }
            }
        }
    }

    let tree = git::tree_paths(&state.root);
    let by_id: HashMap<&str, &ContractFile> = state
        .contracts
        .iter()
        .map(|contract_file| (contract_file.contract.contract_id.as_str(), contract_file))
        .collect();

    let mut dependencies = Vec::new();
    for contract_file in &state.contracts {
        for dependency in &contract_file.contract.dependencies {
            let state_of_dependency =
                evaluate_dependency(state, dependency, &effective, &by_id, &tree, case_sensitive);
            dependencies.push(DependencyReport {
                contract_id: contract_file.contract.contract_id.clone(),
                dependency_id: dependency.dependency_id.clone(),
                dependency_type: dependency_type_name(dependency.kind).to_string(),
                target: dependency.target.clone(),
                state: dep_state_name(state_of_dependency).to_string(),
                blocked: dependency.on_change == OnChange::Block
                    && state_of_dependency == DepState::Unsatisfied,
            });
        }
    }

    Ok(CheckReport {
        repository_id: state.config.repository_id.clone(),
        contracts,
        conflicts,
        dependencies,
    })
}

fn effective_status(
    state: &State,
    contract_file: &ContractFile,
) -> (ContractStatus, Option<String>) {
    if contract_file.contract.status != ContractStatus::Verified {
        return (contract_file.contract.status, None);
    }
    let Some(verification) = &contract_file.contract.verification else {
        return (
            ContractStatus::Completed,
            Some("verification object is missing".into()),
        );
    };

    match git::is_ancestor(&state.root, &verification.verified_commit, "HEAD") {
        Some(true) => {}
        Some(false) => {
            return (
                ContractStatus::Completed,
                Some("verified_commit is not an ancestor of HEAD".into()),
            );
        }
        None => {
            return (
                ContractStatus::Completed,
                Some("could not resolve verified_commit".into()),
            );
        }
    }

    let relative = contract_file
        .path
        .strip_prefix(&state.root)
        .unwrap_or(&contract_file.path)
        .to_string_lossy()
        .replace('\\', "/");

    let Some(verified_bytes) = git::show(&state.root, &verification.verified_commit, &relative)
    else {
        return (
            ContractStatus::Completed,
            Some("contract not found at verified_commit".into()),
        );
    };
    let Ok(verified_value) = serde_json::from_slice::<serde_json::Value>(&verified_bytes) else {
        return (
            ContractStatus::Completed,
            Some("verified_commit content is not JSON".into()),
        );
    };
    let Ok(current_text) = std::fs::read_to_string(&contract_file.path) else {
        return (
            ContractStatus::Completed,
            Some("cannot read the current contract file".into()),
        );
    };
    let Ok(current_value) = serde_json::from_str::<serde_json::Value>(&current_text) else {
        return (
            ContractStatus::Completed,
            Some("current contract file is not JSON".into()),
        );
    };

    if strip_status_and_verification(current_value) == strip_status_and_verification(verified_value)
    {
        if !crate::audit::has_valid_verification_history(
            &state.root,
            &contract_file.contract.contract_id,
        ) {
            return (
                ContractStatus::Completed,
                Some("verification transition is non-conforming".into()),
            );
        }
        (ContractStatus::Verified, None)
    } else {
        (
            ContractStatus::Completed,
            Some("contract content changed since verification".into()),
        )
    }
}

fn strip_status_and_verification(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(object) = value.as_object_mut() {
        object.remove("status");
        object.remove("verification");
    }
    value
}

fn contract_expired(contract: &Contract) -> bool {
    let Some(expires_at) = &contract.expires_at else {
        return false;
    };
    match time::OffsetDateTime::parse(expires_at, &time::format_description::well_known::Rfc3339) {
        Ok(deadline) => deadline <= time::OffsetDateTime::now_utc(),
        Err(_) => false,
    }
}

fn is_active(status: ContractStatus) -> bool {
    // `completed` releases its claims: the work is closed, even if a separate
    // verification has not run yet. Treating it as active produced false
    // conflicts and `[orphaned]` warnings against newer work.
    matches!(
        status,
        ContractStatus::Accepted | ContractStatus::Active | ContractStatus::Blocked
    )
}

fn claim_state(status: ContractStatus) -> &'static str {
    match status {
        ContractStatus::Proposed => "pending",
        ContractStatus::Accepted | ContractStatus::Active | ContractStatus::Blocked => "active",
        ContractStatus::Completed
        | ContractStatus::Verified
        | ContractStatus::Rejected
        | ContractStatus::Cancelled
        | ContractStatus::Abandoned
        | ContractStatus::Superseded => "released",
    }
}

fn modes_conflict(a: ClaimMode, b: ClaimMode) -> bool {
    matches!(
        (a, b),
        (ClaimMode::Exclusive, ClaimMode::Exclusive)
            | (ClaimMode::Exclusive, ClaimMode::Shared)
            | (ClaimMode::Shared, ClaimMode::Exclusive)
    )
}

fn resource_exists(target: &str, tree: &[String], case_sensitive: bool) -> bool {
    if target.contains('*') || target.contains('?') {
        tree.iter()
            .any(|path| glob_match(target, path, case_sensitive))
    } else {
        tree.iter()
            .any(|path| path_eq(path, target, case_sensitive))
    }
}

fn evaluate_dependency(
    state: &State,
    dependency: &Dependency,
    effective: &HashMap<&str, ContractStatus>,
    by_id: &HashMap<&str, &ContractFile>,
    tree: &[String],
    case_sensitive: bool,
) -> DepState {
    if let Some(acknowledgement) = &dependency.acknowledgement {
        return match acknowledgement.state {
            AckState::Waived => DepState::Waived,
            AckState::Satisfied => DepState::Satisfied,
        };
    }

    match (&dependency.kind, &dependency.condition) {
        (DependencyType::Contract, Condition::StatusIs { value }) => {
            match effective.get(dependency.target.as_str()) {
                Some(actual) => {
                    if actual == value {
                        DepState::Satisfied
                    } else {
                        DepState::Unsatisfied
                    }
                }
                None => DepState::Unknown,
            }
        }
        (DependencyType::Contract, Condition::CommitIsAncestor { commit }) => {
            let Some(target_contract) = by_id.get(dependency.target.as_str()) else {
                return DepState::Unknown;
            };
            let relative = target_contract
                .path
                .strip_prefix(&state.root)
                .unwrap_or(&target_contract.path)
                .to_string_lossy()
                .replace('\\', "/");
            let Some(revision) = git::last_commit_for_path(&state.root, &relative) else {
                return DepState::Unknown;
            };
            match git::is_ancestor(&state.root, commit, &revision) {
                Some(true) => DepState::Satisfied,
                Some(false) => DepState::Unsatisfied,
                None => DepState::Unknown,
            }
        }
        (DependencyType::Resource, Condition::Exists) => {
            if resource_exists(&dependency.target, tree, case_sensitive) {
                DepState::Satisfied
            } else {
                DepState::Unsatisfied
            }
        }
        (DependencyType::Resource, Condition::Absent) => {
            if resource_exists(&dependency.target, tree, case_sensitive) {
                DepState::Unsatisfied
            } else {
                DepState::Satisfied
            }
        }
        (DependencyType::Resource, Condition::ContentHashEquals { sha256 }) => {
            let Some(bytes) = git::show(&state.root, "HEAD", &dependency.target) else {
                return DepState::Unsatisfied;
            };
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let actual = hex::encode(hasher.finalize());
            if &actual == sha256 {
                DepState::Satisfied
            } else {
                DepState::Unsatisfied
            }
        }
        (DependencyType::Interface, Condition::ProvidedBy { contract_id }) => {
            let Some(status) = effective.get(contract_id.as_str()) else {
                return DepState::Unknown;
            };
            if *status != ContractStatus::Verified {
                return DepState::Unsatisfied;
            }
            let Some(provider) = by_id.get(contract_id.as_str()) else {
                return DepState::Unknown;
            };
            let provided = provider.contract.scope.claims.iter().any(|claim| {
                matches!(&claim.resource, Resource::Interface { name } if name == &dependency.target)
            });
            if provided {
                DepState::Satisfied
            } else {
                DepState::Unsatisfied
            }
        }
        (DependencyType::External, _) => DepState::Unknown,
        _ => DepState::Unknown,
    }
}

fn gate_main_oid(root: &std::path::Path) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--verify", "--quiet", "gate/main"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!oid.is_empty()).then_some(oid)
}

fn status_name(status: ContractStatus) -> &'static str {
    match status {
        ContractStatus::Proposed => "proposed",
        ContractStatus::Accepted => "accepted",
        ContractStatus::Active => "active",
        ContractStatus::Blocked => "blocked",
        ContractStatus::Completed => "completed",
        ContractStatus::Verified => "verified",
        ContractStatus::Rejected => "rejected",
        ContractStatus::Cancelled => "cancelled",
        ContractStatus::Abandoned => "abandoned",
        ContractStatus::Superseded => "superseded",
    }
}

fn mode_name(mode: ClaimMode) -> &'static str {
    match mode {
        ClaimMode::Exclusive => "exclusive",
        ClaimMode::Shared => "shared",
        ClaimMode::Observe => "observe",
    }
}

fn dependency_type_name(kind: DependencyType) -> &'static str {
    match kind {
        DependencyType::Contract => "contract",
        DependencyType::Resource => "resource",
        DependencyType::Interface => "interface",
        DependencyType::External => "external",
    }
}

fn dep_state_name(state: DepState) -> &'static str {
    match state {
        DepState::Unknown => "unknown",
        DepState::Satisfied => "satisfied",
        DepState::Unsatisfied => "unsatisfied",
        DepState::Waived => "waived",
    }
}
