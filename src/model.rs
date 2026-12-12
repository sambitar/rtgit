use serde::{Deserialize, Serialize};

pub const PROTOCOL: &str = "rtgit/1";

/// Best-effort public relay used by repositories that do not configure one.
pub const DEFAULT_RELAY: &str = "wss://hushrelay.space/rtgit";

pub const KNOWN_CAPABILITIES: &[&str] = &[
    "code.read",
    "code.write",
    "contract.create",
    "contract.accept",
    "contract.verify",
    "contract.admin",
    "map.approve",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub protocol: String,
    pub repository_id: String,
    pub project_name: String,
    #[serde(default)]
    pub matching: Matching,
    #[serde(default)]
    pub sessions: Sessions,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default)]
    pub relays: Vec<RelayEntry>,
    #[serde(default)]
    pub relay_policy: RelayPolicy,
    /// Remote used for gate pushes (defaults to origin when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_remote: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RelayEntry {
    Url(String),
    Detailed {
        url: String,
        #[serde(default)]
        mode: Option<RelayMode>,
        #[serde(default)]
        priority: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayMode {
    Local,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RelayPolicyMode {
    #[default]
    Auto,
    Local,
    Cloud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelayPolicy {
    #[serde(default)]
    pub mode: RelayPolicyMode,
    #[serde(default = "default_true")]
    pub require_tls_for_cloud: bool,
}

impl Default for RelayPolicy {
    fn default() -> Self {
        Self {
            mode: RelayPolicyMode::Auto,
            require_tls_for_cloud: true,
        }
    }
}

impl RelayEntry {
    pub fn url(&self) -> &str {
        match self {
            RelayEntry::Url(url) => url,
            RelayEntry::Detailed { url, .. } => url,
        }
    }

    pub fn mode(&self) -> Option<RelayMode> {
        match self {
            RelayEntry::Url(_) => None,
            RelayEntry::Detailed { mode, .. } => *mode,
        }
    }

    pub fn priority(&self) -> i64 {
        match self {
            RelayEntry::Url(_) => 0,
            RelayEntry::Detailed { priority, .. } => *priority,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Matching {
    #[serde(default = "default_true")]
    pub case_sensitive: bool,
}

impl Default for Matching {
    fn default() -> Self {
        Self {
            case_sensitive: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sessions {
    #[serde(default = "default_heartbeat")]
    pub heartbeat_ms: u64,
    #[serde(default = "default_lease")]
    pub lease_ms: u64,
    #[serde(default = "default_idle")]
    pub idle_ms: u64,
    #[serde(default = "default_expired")]
    pub expired_ms: u64,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            heartbeat_ms: 30_000,
            lease_ms: 90_000,
            idle_ms: 300_000,
            expired_ms: 900_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    pub self_accept: bool,
    #[serde(default)]
    pub self_verify: bool,
    #[serde(default = "default_true")]
    pub evidence_required: bool,
    /// When true, completion also requires at least one passing test/check
    /// evidence entry, not just a commit reference.
    #[serde(default)]
    pub require_test_evidence: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            self_accept: false,
            self_verify: false,
            evidence_required: true,
            require_test_evidence: false,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_heartbeat() -> u64 {
    30_000
}
fn default_lease() -> u64 {
    90_000
}
fn default_idle() -> u64 {
    300_000
}
fn default_expired() -> u64 {
    900_000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registry {
    pub protocol: String,
    pub participants: Vec<Participant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Participant {
    pub participant_id: String,
    #[serde(rename = "type")]
    pub kind: ParticipantType,
    pub name: String,
    pub keys: Vec<Key>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub trust: Trust,
    pub status: RegistryStatus,
    pub confirmed: bool,
    pub enrolled_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Key {
    pub algorithm: KeyAlgorithm,
    pub key: String,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantType {
    Human,
    Ai,
    Automation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Trusted,
    Restricted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryStatus {
    Active,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithm {
    Ssh,
    Openpgp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contract {
    pub protocol: String,
    pub contract_id: String,
    pub repository_id: String,
    pub created_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub assignees: Vec<String>,
    pub intent: Intent,
    pub scope: Scope,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
    pub constraints: Constraints,
    pub completion: Completion,
    pub status: ContractStatus,
    pub verification: Option<Verification>,
    pub superseded_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Intent {
    pub title: String,
    pub description: String,
    pub objective: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scope {
    #[serde(default)]
    pub claims: Vec<Claim>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claim {
    pub claim_id: String,
    pub resource: Resource,
    pub mode: ClaimMode,
    pub purpose: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Resource {
    File { path: String },
    Directory { path: String },
    FileGlob { pattern: String },
    Symbol { name: String },
    Module { name: String },
    Interface { name: String },
    Custom { name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimMode {
    Exclusive,
    Shared,
    Observe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    pub dependency_id: String,
    #[serde(rename = "type")]
    pub kind: DependencyType,
    pub target: String,
    pub condition: Condition,
    pub on_change: OnChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledgement: Option<Acknowledgement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyType {
    Contract,
    Resource,
    Interface,
    External,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Condition {
    StatusIs {
        value: ContractStatus,
    },
    CommitIsAncestor {
        commit: String,
    },
    Exists,
    Absent,
    ContentHashEquals {
        sha256: String,
    },
    ProvidedBy {
        contract_id: String,
    },
    Acknowledged {
        #[serde(default)]
        note: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnChange {
    Notify,
    Block,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acknowledgement {
    pub state: AckState,
    pub by: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AckState {
    Satisfied,
    Waived,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Constraints {
    pub allow_create: bool,
    pub allow_delete: bool,
    pub allow_api_breaking_changes: bool,
    /// Require at least one passing check/test evidence entry for this
    /// contract, in addition to the repository-wide policy.
    #[serde(default)]
    pub require_test_evidence: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Completion {
    #[serde(default)]
    pub expected_outputs: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Evidence {
    Commit {
        #[serde(rename = "ref")]
        commit_ref: String,
    },
    Check {
        name: String,
        command: String,
        result: CheckResult,
        at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckResult {
    Pass,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractStatus {
    Proposed,
    Accepted,
    Active,
    Blocked,
    Completed,
    Verified,
    Rejected,
    Cancelled,
    Abandoned,
    Superseded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    pub verified_commit: String,
    pub verified_by: String,
    pub method: VerificationMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMethod {
    Review,
    Automated,
    #[serde(rename = "self")]
    SelfVerify,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMap {
    pub protocol: String,
    pub repository_id: String,
    #[serde(default)]
    pub relations: Vec<Relation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Relation {
    pub relation_id: String,
    pub from: Resource,
    pub to: Resource,
    #[serde(rename = "type")]
    pub kind: RelationType,
    pub rationale: String,
    pub created_by: String,
    pub status: RelationStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationStatus {
    Proposed,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationType {
    DependsOn,
    Implements,
    Exposes,
    Consumes,
    Owns,
    Tests,
    Documents,
    RelatedTo,
}

impl ContractStatus {
    pub fn as_str(self) -> &'static str {
        match self {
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
}
