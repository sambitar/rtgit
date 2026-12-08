use crate::matching;
use crate::model::*;
use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct ContractFile {
    pub path: PathBuf,
    pub contract: Contract,
}

pub struct State {
    pub root: PathBuf,
    pub config: Config,
    pub registry: Registry,
    pub map: ProjectMap,
    pub contracts: Vec<ContractFile>,
}

impl State {
    pub fn load(root: &Path) -> Result<Self> {
        let rtgit = root.join(".rtgit");
        let config: Config = read_json(&rtgit.join("config.json"))?;
        let registry: Registry = read_json(&rtgit.join("registry.json"))?;
        let map: ProjectMap = read_json(&rtgit.join("project-map.json"))?;

        let mut contracts = Vec::new();
        let contracts_dir = rtgit.join("contracts");
        if contracts_dir.is_dir() {
            for entry in fs::read_dir(&contracts_dir)
                .with_context(|| format!("reading {}", contracts_dir.display()))?
            {
                let entry = entry?;
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("json") {
                    let contract: Contract = read_json(&path)?;
                    contracts.push(ContractFile { path, contract });
                }
            }
        }
        contracts.sort_by(|a, b| a.path.cmp(&b.path));

        Ok(Self {
            root: root.to_path_buf(),
            config,
            registry,
            map,
            contracts,
        })
    }

    /// Load `.rtgit` state as it exists at a Git revision (for gate checks).
    /// Contract paths are virtual: only their parsed contents are used.
    pub fn load_at(root: &Path, revision: &str) -> Result<Self> {
        let from_git = |path: &str| -> Result<Vec<u8>> {
            crate::git::show(root, revision, path)
                .with_context(|| format!("{path} is missing at {revision}"))
        };
        let config: Config = serde_json::from_slice(&from_git(".rtgit/config.json")?)
            .context("parsing .rtgit/config.json at revision")?;
        let registry: Registry = serde_json::from_slice(&from_git(".rtgit/registry.json")?)
            .context("parsing .rtgit/registry.json at revision")?;
        let map: ProjectMap = serde_json::from_slice(&from_git(".rtgit/project-map.json")?)
            .context("parsing .rtgit/project-map.json at revision")?;

        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-tree",
                "-r",
                "--name-only",
                revision,
                ".rtgit/contracts/",
            ])
            .output()
            .context("listing contracts at revision")?;
        if !output.status.success() {
            anyhow::bail!(
                "cannot list contracts at {revision}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        let mut contracts = Vec::new();
        for relative in String::from_utf8_lossy(&output.stdout).lines() {
            if !relative.ends_with(".json") {
                continue;
            }
            let bytes = crate::git::show(root, revision, relative)
                .with_context(|| format!("{relative} is missing at {revision}"))?;
            contracts.push(ContractFile {
                path: root.join(relative),
                contract: serde_json::from_slice(&bytes)
                    .with_context(|| format!("parsing {relative} at {revision}"))?,
            });
        }
        contracts.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Self {
            root: root.to_path_buf(),
            config,
            registry,
            map,
            contracts,
        })
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub level: Level,
    pub file: String,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn error(&mut self, file: impl Into<String>, message: impl Into<String>) {
        self.issues.push(Issue {
            level: Level::Error,
            file: file.into(),
            message: message.into(),
        });
    }

    pub fn warn(&mut self, file: impl Into<String>, message: impl Into<String>) {
        self.issues.push(Issue {
            level: Level::Warning,
            file: file.into(),
            message: message.into(),
        });
    }

    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|issue| issue.level == Level::Error)
    }

    pub fn error_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.level == Level::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.level == Level::Warning)
            .count()
    }
}

pub fn is_prefixed_ulid(id: &str, prefix: &str) -> bool {
    let Some(rest) = id.strip_prefix(prefix) else {
        return false;
    };
    if rest.len() != 26 {
        return false;
    }
    rest.chars().all(|c| {
        c.is_ascii_digit() || (c.is_ascii_uppercase() && !matches!(c, 'I' | 'L' | 'O' | 'U'))
    })
}

fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

pub fn is_commit_oid(text: &str) -> bool {
    is_lower_hex(text, 40) || is_lower_hex(text, 64)
}

fn is_sha256(text: &str) -> bool {
    is_lower_hex(text, 64)
}

pub fn is_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[bytes.len() - 1] != b'Z'
    {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && digits(11..13)
        && digits(14..16)
        && digits(17..19))
    {
        return false;
    }
    if bytes.len() == 20 {
        return true;
    }
    bytes[19] == b'.'
        && bytes.len() > 21
        && bytes[20..bytes.len() - 1].iter().all(u8::is_ascii_digit)
}

fn rel_file(state: &State, path: &Path) -> String {
    path.strip_prefix(&state.root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn validate(state: &State) -> Report {
    let mut report = Report::default();

    check_config(state, &mut report);
    check_registry(state, &mut report);

    let participants: HashMap<&str, &Participant> = state
        .registry
        .participants
        .iter()
        .map(|participant| (participant.participant_id.as_str(), participant))
        .collect();

    check_map(state, &participants, &mut report);

    let mut contract_ids: HashSet<String> = HashSet::new();
    let mut claim_ids: HashSet<String> = HashSet::new();
    let mut dependency_ids: HashSet<String> = HashSet::new();

    for contract_file in &state.contracts {
        let file = rel_file(state, &contract_file.path);
        if !contract_ids.insert(contract_file.contract.contract_id.clone()) {
            report.error(
                &file,
                format!(
                    "duplicate contract_id {}",
                    contract_file.contract.contract_id
                ),
            );
        }
        check_contract(
            state,
            contract_file,
            &file,
            &participants,
            &mut claim_ids,
            &mut dependency_ids,
            &mut report,
        );
    }

    for contract_file in &state.contracts {
        let file = rel_file(state, &contract_file.path);
        if let Some(next) = &contract_file.contract.superseded_by
            && !contract_ids.contains(next.as_str())
        {
            report.error(
                &file,
                format!("superseded_by references unknown contract {next}"),
            );
        }
        for dependency in &contract_file.contract.dependencies {
            let target = match &dependency.condition {
                Condition::ProvidedBy { contract_id } => Some(contract_id.as_str()),
                _ if dependency.kind == DependencyType::Contract => {
                    Some(dependency.target.as_str())
                }
                _ => None,
            };
            if let Some(target) = target
                && !contract_ids.contains(target)
            {
                report.warn(
                    &file,
                    format!(
                        "dependency {} targets contract {target}, which is not present",
                        dependency.dependency_id
                    ),
                );
            }
        }
    }

    report
}

fn check_config(state: &State, report: &mut Report) {
    let file = ".rtgit/config.json";
    if state.config.protocol != PROTOCOL {
        report.error(file, format!("protocol must be {PROTOCOL}"));
    }
    if !is_prefixed_ulid(&state.config.repository_id, "repo_") {
        report.error(file, "repository_id must be repo_<ULID>");
    }
    if state.config.project_name.trim().is_empty() {
        report.error(file, "project_name must not be empty");
    }
    let sessions = &state.config.sessions;
    if sessions.heartbeat_ms == 0 {
        report.error(file, "sessions.heartbeat_ms must be greater than zero");
    }
    if sessions.lease_ms == 0 {
        report.error(file, "sessions.lease_ms must be greater than zero");
    }
    if sessions.idle_ms == 0 {
        report.error(file, "sessions.idle_ms must be greater than zero");
    }
    if sessions.expired_ms == 0 {
        report.error(file, "sessions.expired_ms must be greater than zero");
    }
}

fn check_registry(state: &State, report: &mut Report) {
    let file = ".rtgit/registry.json";
    if state.registry.protocol != PROTOCOL {
        report.error(file, format!("protocol must be {PROTOCOL}"));
    }
    if state.registry.participants.is_empty() {
        report.error(file, "registry must contain at least one participant");
    }

    let mut ids: HashSet<&str> = HashSet::new();
    for participant in &state.registry.participants {
        if !ids.insert(participant.participant_id.as_str()) {
            report.error(
                file,
                format!("duplicate participant_id {}", participant.participant_id),
            );
        }
    }

    for participant in &state.registry.participants {
        let label = format!("participant {}", participant.participant_id);
        if !is_prefixed_ulid(&participant.participant_id, "prt_") {
            report.error(file, format!("{label}: participant_id must be prt_<ULID>"));
        }
        if participant.name.trim().is_empty() {
            report.error(file, format!("{label}: name must not be empty"));
        }
        if participant.keys.is_empty() {
            report.error(file, format!("{label}: at least one key is required"));
        }
        for key in &participant.keys {
            if key.key.trim().is_empty() {
                report.error(file, format!("{label}: key material must not be empty"));
            }
            if key.fingerprint.trim().is_empty() {
                report.error(file, format!("{label}: key fingerprint must not be empty"));
            }
            if let Some(added_by) = &key.added_by
                && (!is_prefixed_ulid(added_by, "prt_") || !ids.contains(added_by.as_str()))
            {
                report.error(
                    file,
                    format!("{label}: key added_by references unknown participant {added_by}"),
                );
            }
            if let Some(added_at) = &key.added_at
                && !is_timestamp(added_at)
            {
                report.error(
                    file,
                    format!("{label}: key added_at is not an RFC 3339 UTC timestamp"),
                );
            }
        }
        for capability in &participant.capabilities {
            if !KNOWN_CAPABILITIES.contains(&capability.as_str()) {
                report.warn(
                    file,
                    format!("{label}: unknown capability '{capability}' is ignored"),
                );
            }
        }
        if !is_prefixed_ulid(&participant.enrolled_by, "prt_") {
            report.error(file, format!("{label}: enrolled_by must be prt_<ULID>"));
        } else if !ids.contains(participant.enrolled_by.as_str()) {
            report.error(
                file,
                format!(
                    "{label}: enrolled_by references unknown participant {}",
                    participant.enrolled_by
                ),
            );
        }
        if let Some(created_at) = &participant.created_at
            && !is_timestamp(created_at)
        {
            report.error(
                file,
                format!("{label}: created_at is not an RFC 3339 UTC timestamp"),
            );
        }
        if let Some(updated_at) = &participant.updated_at
            && !is_timestamp(updated_at)
        {
            report.error(
                file,
                format!("{label}: updated_at is not an RFC 3339 UTC timestamp"),
            );
        }
    }
}

fn check_map(state: &State, participants: &HashMap<&str, &Participant>, report: &mut Report) {
    let file = ".rtgit/project-map.json";
    if state.map.protocol != PROTOCOL {
        report.error(file, format!("protocol must be {PROTOCOL}"));
    }
    if state.map.repository_id != state.config.repository_id {
        report.error(file, "repository_id does not match config.json");
    }

    let mut ids: HashSet<&str> = HashSet::new();
    for relation in &state.map.relations {
        let label = format!("relation {}", relation.relation_id);
        if !is_prefixed_ulid(&relation.relation_id, "rel_") {
            report.error(file, format!("{label}: relation_id must be rel_<ULID>"));
        }
        if !ids.insert(relation.relation_id.as_str()) {
            report.error(file, format!("{label}: duplicate relation_id"));
        }
        if relation.rationale.trim().is_empty() {
            report.error(file, format!("{label}: rationale must not be empty"));
        }
        check_resource(&relation.from, file, &label, report);
        check_resource(&relation.to, file, &label, report);
        if !participants.contains_key(relation.created_by.as_str()) {
            report.error(file, format!("{label}: created_by is not enrolled"));
        }

        match relation.status {
            RelationStatus::Approved => match &relation.approved_by {
                None => report.error(
                    file,
                    format!("{label}: approved relation requires approved_by"),
                ),
                Some(approved_by) => match participants.get(approved_by.as_str()) {
                    None => report.error(file, format!("{label}: approved_by is not enrolled")),
                    Some(approver) => {
                        if approver.kind != ParticipantType::Human {
                            report.error(
                                file,
                                format!("{label}: only a human participant may approve relations"),
                            );
                        }
                        if !approver.capabilities.iter().any(|cap| cap == "map.approve") {
                            report.error(file, format!("{label}: approver lacks map.approve"));
                        }
                        if approver.status != RegistryStatus::Active || !approver.confirmed {
                            report.error(
                                file,
                                format!(
                                    "{label}: approver is not an active, confirmed participant"
                                ),
                            );
                        }
                    }
                },
            },
            _ => {
                if relation.approved_by.is_some() {
                    report.warn(
                        file,
                        format!("{label}: approved_by set on a non-approved relation"),
                    );
                }
            }
        }
    }
}

fn check_resource(resource: &Resource, file: &str, label: &str, report: &mut Report) {
    match resource {
        Resource::File { path } | Resource::Directory { path } => {
            if let Err(err) = matching::validate_path(path) {
                report.error(file, format!("{label}: invalid path '{path}': {err}"));
            }
        }
        Resource::FileGlob { pattern } => {
            if let Err(err) = matching::validate_glob(pattern) {
                report.error(file, format!("{label}: invalid glob '{pattern}': {err}"));
            }
        }
        Resource::Symbol { name }
        | Resource::Module { name }
        | Resource::Interface { name }
        | Resource::Custom { name } => {
            if name.trim().is_empty() {
                report.error(file, format!("{label}: resource name must not be empty"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_contract(
    state: &State,
    contract_file: &ContractFile,
    file: &str,
    participants: &HashMap<&str, &Participant>,
    claim_ids: &mut HashSet<String>,
    dependency_ids: &mut HashSet<String>,
    report: &mut Report,
) {
    let contract = &contract_file.contract;

    if contract.protocol != PROTOCOL {
        report.error(file, format!("protocol must be {PROTOCOL}"));
    }
    if contract.repository_id != state.config.repository_id {
        report.error(file, "repository_id does not match config.json");
    }
    if !is_prefixed_ulid(&contract.contract_id, "ctr_") {
        report.error(file, "contract_id must be ctr_<ULID>");
    }
    let stem = contract_file
        .path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    if stem != contract.contract_id {
        report.error(
            file,
            format!(
                "file name must match contract_id (expected {}.json)",
                contract.contract_id
            ),
        );
    }

    if !is_prefixed_ulid(&contract.created_by, "prt_") {
        report.error(file, "created_by must be prt_<ULID>");
    } else if !participants.contains_key(contract.created_by.as_str()) {
        report.error(file, "created_by is not enrolled");
    }

    match (&contract.session_id, &contract.expires_at) {
        (Some(session_id), Some(expires_at)) => {
            if !is_prefixed_ulid(session_id, "ses_") {
                report.error(file, "session_id must be ses_<ULID>");
            }
            if time::OffsetDateTime::parse(
                expires_at,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
            {
                report.error(file, "expires_at must be an RFC3339 timestamp");
            }
        }
        (None, None) => {}
        _ => report.error(
            file,
            "session_id and expires_at must be set together for a session-scoped contract",
        ),
    }

    if contract.assignees.is_empty() && contract.status != ContractStatus::Proposed {
        report.error(
            file,
            "only proposed contracts may be unassigned; claim one before accepting",
        );
    }
    let mut seen_assignees: HashSet<&str> = HashSet::new();
    for assignee in &contract.assignees {
        if !seen_assignees.insert(assignee.as_str()) {
            report.warn(file, format!("duplicate assignee {assignee}"));
        }
        match participants.get(assignee.as_str()) {
            None => report.error(file, format!("assignee {assignee} is not enrolled")),
            Some(participant) => {
                if !is_prefixed_ulid(assignee, "prt_") {
                    report.error(file, format!("assignee {assignee} must be prt_<ULID>"));
                }
                if participant.status != RegistryStatus::Active {
                    report.error(file, format!("assignee {assignee} is revoked"));
                }
                if !participant.confirmed {
                    report.error(file, format!("assignee {assignee} is not confirmed"));
                }
            }
        }
    }

    if contract.intent.title.trim().is_empty() {
        report.error(file, "intent.title must not be empty");
    }
    if contract.intent.description.trim().is_empty() {
        report.error(file, "intent.description must not be empty");
    }
    if contract.intent.objective.trim().is_empty() {
        report.error(file, "intent.objective must not be empty");
    }

    for claim in &contract.scope.claims {
        if !is_prefixed_ulid(&claim.claim_id, "clm_") {
            report.error(
                file,
                format!("claim {}: claim_id must be clm_<ULID>", claim.claim_id),
            );
        }
        if !claim_ids.insert(claim.claim_id.clone()) {
            report.error(file, format!("duplicate claim_id {}", claim.claim_id));
        }
        check_resource(
            &claim.resource,
            file,
            &format!("claim {}", claim.claim_id),
            report,
        );
        if claim.purpose.trim().is_empty() {
            report.error(
                file,
                format!("claim {}: purpose must not be empty", claim.claim_id),
            );
        }
    }

    for dependency in &contract.dependencies {
        if !is_prefixed_ulid(&dependency.dependency_id, "dep_") {
            report.error(
                file,
                format!(
                    "dependency {}: id must be dep_<ULID>",
                    dependency.dependency_id
                ),
            );
        }
        if !dependency_ids.insert(dependency.dependency_id.clone()) {
            report.error(
                file,
                format!("duplicate dependency_id {}", dependency.dependency_id),
            );
        }
        check_dependency(dependency, participants, file, report);
    }

    for output in &contract.completion.expected_outputs {
        if output.trim().is_empty() {
            report.error(
                file,
                "completion.expected_outputs entries must not be empty",
            );
        }
    }
    for evidence in &contract.completion.evidence {
        match evidence {
            Evidence::Commit { commit_ref } => {
                if !is_commit_oid(commit_ref) {
                    report.error(
                        file,
                        format!("evidence commit '{commit_ref}' is not a full commit id"),
                    );
                }
            }
            Evidence::Check {
                name,
                command,
                at,
                commit,
                ..
            } => {
                if name.trim().is_empty() {
                    report.error(file, "evidence check name must not be empty");
                }
                if command.trim().is_empty() {
                    report.error(file, "evidence check command must not be empty");
                }
                if !is_timestamp(at) {
                    report.error(file, "evidence check at is not an RFC 3339 UTC timestamp");
                }
                if let Some(commit) = commit
                    && !is_commit_oid(commit)
                {
                    report.error(file, "evidence check commit is not a full commit id");
                }
            }
        }
    }

    if state.config.policy.evidence_required
        && matches!(
            contract.status,
            ContractStatus::Completed | ContractStatus::Verified
        )
        && contract.completion.evidence.is_empty()
    {
        report.error(file, "completed or verified contract has no evidence");
    }
    if (state.config.policy.require_test_evidence || contract.constraints.require_test_evidence)
        && matches!(
            contract.status,
            ContractStatus::Completed | ContractStatus::Verified
        )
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
        report.error(
            file,
            "policy requires at least one passing test/check evidence entry",
        );
    }

    match contract.status {
        ContractStatus::Verified => {
            if contract.verification.is_none() {
                report.error(file, "status verified requires a verification object");
            }
        }
        ContractStatus::Superseded => {
            if contract.superseded_by.is_none() {
                report.error(file, "status superseded requires superseded_by");
            }
        }
        _ => {
            if contract.superseded_by.is_some() {
                report.warn(
                    file,
                    "superseded_by is set on a contract whose status is not superseded",
                );
            }
        }
    }

    if let Some(next) = &contract.superseded_by
        && !is_prefixed_ulid(next, "ctr_")
    {
        report.error(file, "superseded_by must be ctr_<ULID>");
    }

    if let Some(verification) = &contract.verification {
        if !is_commit_oid(&verification.verified_commit) {
            report.error(file, "verification.verified_commit is not a full commit id");
        }
        if !is_prefixed_ulid(&verification.verified_by, "prt_") {
            report.error(file, "verification.verified_by must be prt_<ULID>");
        }
        match participants.get(verification.verified_by.as_str()) {
            None => report.error(file, "verification.verified_by is not enrolled"),
            Some(verifier) => {
                if verifier.status != RegistryStatus::Active || !verifier.confirmed {
                    report.error(file, "verifier is not an active, confirmed participant");
                }
                match verification.method {
                    VerificationMethod::SelfVerify => {
                        if !state.config.policy.self_verify {
                            report.error(file, "self verification is not allowed by policy");
                        }
                        if verifier.trust != Trust::Trusted {
                            report.error(file, "self verification requires a trusted participant");
                        }
                        if !contract
                            .assignees
                            .iter()
                            .any(|a| a == &verification.verified_by)
                        {
                            report.error(file, "self verifier must be an assignee");
                        }
                    }
                    _ => {
                        if !verifier
                            .capabilities
                            .iter()
                            .any(|cap| cap == "contract.verify")
                        {
                            report.error(file, "verifier lacks the contract.verify capability");
                        }
                    }
                }
            }
        }
    }
}

fn check_dependency(
    dependency: &Dependency,
    participants: &HashMap<&str, &Participant>,
    file: &str,
    report: &mut Report,
) {
    let label = format!("dependency {}", dependency.dependency_id);

    use Condition::*;
    use DependencyType::*;
    let op_matches_type = matches!(
        (&dependency.kind, &dependency.condition),
        (Contract, StatusIs { .. })
            | (Contract, CommitIsAncestor { .. })
            | (Resource, Exists)
            | (Resource, Absent)
            | (Resource, ContentHashEquals { .. })
            | (Interface, ProvidedBy { .. })
            | (External, Acknowledged { .. })
    );
    if !op_matches_type {
        report.error(
            file,
            format!("{label}: condition does not match the dependency type"),
        );
    }

    match dependency.kind {
        DependencyType::Contract => {
            if !is_prefixed_ulid(&dependency.target, "ctr_") {
                report.error(file, format!("{label}: contract target must be ctr_<ULID>"));
            }
        }
        DependencyType::Resource => {
            let result = if dependency.target.contains('*') || dependency.target.contains('?') {
                matching::validate_glob(&dependency.target)
            } else {
                matching::validate_path(&dependency.target)
            };
            if let Err(err) = result {
                report.error(file, format!("{label}: invalid resource target: {err}"));
            }
        }
        DependencyType::Interface | DependencyType::External => {
            if dependency.target.trim().is_empty() {
                report.error(file, format!("{label}: target must not be empty"));
            }
        }
    }

    match &dependency.condition {
        Condition::CommitIsAncestor { commit } => {
            if !is_commit_oid(commit) {
                report.error(file, format!("{label}: commit is not a full commit id"));
            }
        }
        Condition::ContentHashEquals { sha256 } => {
            if !is_sha256(sha256) {
                report.error(
                    file,
                    format!("{label}: sha256 must be 64 lowercase hex characters"),
                );
            }
        }
        Condition::ProvidedBy { contract_id } if !is_prefixed_ulid(contract_id, "ctr_") => {
            report.error(file, format!("{label}: contract_id must be ctr_<ULID>"));
        }
        _ => {}
    }

    if let Some(acknowledgement) = &dependency.acknowledgement
        && (!is_prefixed_ulid(&acknowledgement.by, "prt_")
            || !participants.contains_key(acknowledgement.by.as_str()))
    {
        report.error(
            file,
            format!("{label}: acknowledgement.by is not an enrolled participant"),
        );
    }
}
