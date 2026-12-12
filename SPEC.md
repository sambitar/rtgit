# RTGit Protocol Specification

**Version:** `rtgit/1` — working draft v0.1, pre-implementation
**Status:** Normative draft. Behavior marked *advisory* is derived and non-authoritative.
**Companion documents:** [GLOSSARY.md](GLOSSARY.md), [docs/adr/](docs/adr/)

---

## 1. Scope

RTGit coordinates humans, AI participants, and automation working in one Git repository. Durable coordination state lives as files on the default branch, and every contract revision is a Git commit. Clients derive conflicts, dependency state, and claim lifecycles locally from Git; an authenticated relay distributes signed presence and change announcements. User-facing write, session, join, and announcement commands require a reachable relay, while read-only local commands work offline. RTGit does not control participants, lock files, assign work, or resolve merges. Cross-repository and submodule coordination are out of scope for `rtgit/1`.

---

## 2. Non-negotiable rules

1. Git is the only authority for durable state. Nothing on the relay is authoritative.
2. Only the default branch is authoritative; other branches and worktrees are snapshots.
3. A contract revision is a commit; revision order is Git history.
4. Participant identity is a set of Git signing keys pinned in the registry.
5. Claims are advisory. RTGit never prevents a write.
6. Dependencies are explicit declarations in contracts, never inferred from the project map.
7. Confidentiality and write authority are the Git host's access control, not RTGit key management.
8. Every fact a participant acts on must be readable from Git; announcements are hints only.
9. A completed contract is not verified. Verification is a separate signed transition.
10. Session presence never rewrites durable contract status. A session-scoped
    contract's claims stop at its `expires_at`; the contract file is unchanged.
11. Enrollment is by a human, or by an agent under a human-signed, revocable
    join policy with bounded capabilities; revocation remains human-only.

---

## 3. Repository layout

On the default branch:

```text
.rtgit/
├── config.json
├── registry.json
├── project-map.json
└── contracts/
    └── <contract_id>.json
```

All files are UTF-8 JSON. Formatting is not semantic. Objects MUST NOT contain duplicate keys or non-finite numbers. Unknown members MUST be preserved by writers and ignored by readers.

### 3.1 `config.json`

```json
{
  "protocol": "rtgit/1",
  "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
  "project_name": "example-project",
  "matching": { "case_sensitive": true },
  "sessions": {
    "heartbeat_ms": 30000,
    "lease_ms": 90000,
    "idle_ms": 300000,
    "expired_ms": 900000
  },
  "policy": {
    "self_accept": false,
    "self_verify": false,
    "evidence_required": true
  },
  "relays": [
    { "url": "ws://127.0.0.1:8787", "mode": "local", "priority": 10 }
  ],
  "relay_policy": {
    "mode": "auto",
    "require_tls_for_cloud": true
  }
}
```

Defaults when a member is absent: `matching.case_sensitive = true`; session timings as shown; all policy flags `false` except `evidence_required = true`; `relays = []`; `relay_policy.mode = "auto"` and `relay_policy.require_tls_for_cloud = true`.

A relay entry is either a URL string or an object with `url`, optional `mode` (`local` or `cloud`), and optional integer `priority` (higher wins). `relay_policy.mode` is `auto`, `local`, or `cloud`. In `auto`, a local/file Git remote selects a loopback relay and a hosted remote selects a cloud relay. Non-loopback relays MUST use `wss://`; plain `ws://` is allowed only for `127.0.0.1`, `::1`, and `localhost`.

`repository_id` is generated once by `rtgit init` as `repo_<ULID>` and is never derived from a remote URL or a commit. Every clone, worktree, and fork that carries the config shares the coordination context. Changing it is re-initialization, not an update.

### 3.2 Authority

Only `.rtgit/` at the default branch head is authoritative. A client MUST resolve coordination state from the default branch and MUST NOT treat a feature branch's `.rtgit/` as truth.

---

## 4. Identifiers and time

- IDs are ULIDs with a lowercase prefix: `repo_`, `prt_`, `ctr_`, `clm_`, `dep_`, `rel_`, `ses_`. An ID is immutable once assigned.
- Timestamps are RFC 3339 UTC and *advisory*. Git commit timestamps are the durable record.
- Paths are repository-relative POSIX paths.

---

## 5. Participants and the registry

### 5.1 Registry record

```json
{
  "participant_id": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0",
  "type": "ai",
  "name": "Backend Developer",
  "keys": [
    {
      "algorithm": "ssh",
      "key": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI...",
      "fingerprint": "SHA256:...",
      "added_by": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
      "added_at": "2026-12-07T10:00:00Z"
    }
  ],
  "capabilities": ["code.write", "contract.create"],
  "trust": "trusted",
  "status": "active",
  "confirmed": true,
  "enrolled_by": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9",
  "created_at": "2026-12-07T10:00:00Z",
  "updated_at": "2026-12-07T10:00:00Z"
}
```

| Field | Type | Rules |
|---|---|---|
| `participant_id` | string | Globally unique `prt_<ULID>`; reusable across repositories |
| `type` | enum | `human`, `ai`, `automation` |
| `name` | string | Display only |
| `keys` | array | At least one key; current keys only |
| `capabilities` | array | From the v1 vocabulary below |
| `trust` | enum | `trusted` or `restricted` (default `restricted`) |
| `status` | enum | `active` or `revoked` |
| `confirmed` | boolean | Proof of possession completed |
| `enrolled_by` | string | `participant_id` of the enrolling participant |
| `created_at`, `updated_at` | timestamp | Advisory |

A key object: `algorithm` is `ssh` or `openpgp`; `key` is an OpenSSH authorized-keys line or an armored OpenPGP public key; `fingerprint` is the canonical fingerprint for that algorithm; `added_by` and `added_at` are advisory.

**Capability vocabulary (v1):** `code.read`, `code.write`, `contract.create`, `contract.accept`, `contract.verify`, `contract.admin`, `map.approve`. Unknown capability strings MUST be ignored and MUST NOT grant authority.

**Trust semantics:** only `trusted` participants are eligible for the `self_accept` and `self_verify` policies. `restricted` participants always require another participant's acceptance and verification.

### 5.2 Enrollment

1. An already-enrolled participant commits the new record to `registry.json`, signed with a pinned key. The record starts with `confirmed: false`.
2. The new participant signs an acknowledgment commit with a pinned key, setting `confirmed: true`.
3. Until `confirmed`, the participant MUST NOT be treated as active for authorization.

Enrollment authority beyond step 1 is the Git host's: deployments SHOULD protect `registry.json` with branch protection, required reviews, and CODEOWNERS naming humans.

A deployment MAY instead publish a human-signed `.rtgit/join-policy.json` and
allow an agent to self-enroll under it. Under that policy the agent adds its
own record with `confirmed: false`, signs it with its own pinned key, and signs
the acknowledgment. The host gate and audit MUST verify that the record's
type, capabilities, and trust match the policy, that `enrolled_by` is a human,
and that the signing key is the record's key. The policy is human-only to
change and is revoked by changing or removing it; participant revocation
remains human-only.

### 5.3 Key rotation and revocation

- Adding or removing a key requires a signed commit by a currently pinned key of the same participant, or by a holder of `contract.admin`.
- Revocation is a signed commit setting `status` to `revoked`. It is effective at the next fetch of a given observer; the protocol cannot recall local edits or host credentials. Host account access MUST be revoked separately.
- Removed keys remain visible in Git history only; the registry lists current keys.

### 5.4 Open join policy

```json
{
  "protocol": "rtgit/1",
  "agent_self_enroll": true,
  "allowed_types": ["ai", "automation"],
  "capabilities": ["code.read", "code.write", "contract.create", "contract.accept", "contract.verify"],
  "trust": "trusted"
}
```

The file is committed by a human. An agent may add its own record only when
`agent_self_enroll` is true, its type is listed, its capabilities are a subset
of the policy's, its trust equals the policy's, and its key signs the commit.
A policy change is a human commit; setting `agent_self_enroll` to false or
removing the file stops new self-enrollment without revoking existing
participants.

---

## 6. Contracts

### 6.1 Record

```json
{
  "protocol": "rtgit/1",
  "contract_id": "ctr_01JBXB4H6N8P0R2T4V6X8Z0A2C",
  "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
  "created_by": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0",
  "session_id": "ses_01JBXF0P1V3X5Z7B9D1F3H5J7M",
  "expires_at": "2026-12-08T03:00:00Z",
  "assignees": ["prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0"],
  "intent": {
    "title": "Implement refresh tokens",
    "description": "Add refresh token rotation",
    "objective": "Secure authentication lifecycle"
  },
  "scope": {
    "claims": [
      {
        "claim_id": "clm_01JBXB5J7Q9S1V3W5Y7A9C1E3G",
        "resource": { "type": "file_glob", "pattern": "src/auth/**" },
        "mode": "exclusive",
        "purpose": "Implement refresh token rotation"
      }
    ]
  },
  "dependencies": [],
  "constraints": {
    "allow_create": true,
    "allow_delete": false,
    "allow_api_breaking_changes": false
  },
  "completion": {
    "expected_outputs": ["Refresh token implementation", "Automated tests"],
    "evidence": []
  },
  "status": "proposed",
  "verification": null,
  "superseded_by": null
}
```

Rules:

- `created_by` never changes.
- `assignees` MUST contain at least one `participant_id`; every assignee MUST be an active, confirmed participant.
- `session_id` and `expires_at` are either both present (a session-scoped contract) or both absent (a standing contract). `session_id` is `ses_<ULID>`; `expires_at` is RFC3339 UTC.
- A session-scoped contract binds work to a session and has a hard expiry. Once `expires_at` passes, its claims are no longer active; the stored `status` is not rewritten. A standing contract has no implicit expiry.
- Standing contracts may only be created directly in `active` by a trusted creator under `self_accept`; session-scoped contracts may be proposed by one participant for another participant's session and accepted/activated by its assignee (subject to host policy; see §12).
- `constraints` are advisory declarations for reviewers and tools. The protocol does not enforce them.
- There is no revision number, revision hash, or timestamp in the record; Git supplies all three.
- Status changes are ordinary commits that modify `status` (and verification fields where applicable).

Claim record: `claim_id`, `resource` (§7), `mode` ∈ `exclusive | shared | observe`, `purpose`.

Dependency record: see §6.6.

### 6.2 Statuses

| Status | Meaning |
|---|---|
| `proposed` | Declared; not yet accepted |
| `accepted` | Scope and authorization confirmed |
| `active` | Work underway |
| `blocked` | Nonterminal; work paused |
| `completed` | Output and evidence submitted |
| `verified` | Completion independently confirmed |
| `rejected` | Completion refused |
| `cancelled` | Withdrawn by the creator or an administrator |
| `abandoned` | Dropped by an assignee |
| `superseded` | Replaced by another contract |

Closed statuses: `rejected`, `cancelled`, `abandoned`, `superseded`. `verified` is closed for further work but may transition to `superseded`.

**Effective status.** A client MUST compute the effective status as follows: if the stored status is `verified` and its verification is stale or invalid (§6.7), the effective status is `completed`. If `expires_at` is present and is not in the future, the effective status is `abandoned` for claim derivation and conflict evaluation, regardless of the stored status. Otherwise the effective status equals the stored status.

### 6.3 Transitions and guards

| From | To | Actor | Guard |
|---|---|---|---|
| — | `proposed` | creator | `contract.create`; if any claim is `exclusive` or `shared`, also `code.write` |
| — | `active` | creator | Same as creation, plus `self_accept` policy and `trusted` |
| `proposed` | `accepted` | reviewer | `contract.accept`, or creator when `self_accept` and `trusted` |
| `proposed` | `rejected` | reviewer | `contract.accept` |
| `proposed` | `cancelled` | creator or admin | `contract.admin` for admin |
| `proposed` | `abandoned` | assignee | — |
| `accepted` | `active` | assignee | — |
| `accepted` | `blocked` | assignee | — |
| `accepted` | `abandoned` | assignee | — |
| `accepted` | `cancelled` | creator or admin | `contract.admin` for admin |
| `accepted` | `superseded` | creator or admin | `superseded_by` set |
| `active` ⇄ `blocked` | | assignee | — |
| `active`/`blocked` | `abandoned` | assignee | — |
| `active` | `completed` | assignee | Evidence present when `evidence_required` |
| `completed` | `active` | assignee | Rework |
| `completed` | `verified` | reviewer | `contract.verify`; not the completer unless `self_verify` and `trusted` |
| `completed` | `rejected` | reviewer | `contract.verify` |
| `completed` | `cancelled` | creator or admin | `contract.admin` for admin |
| `completed` | `abandoned` | assignee | — |
| `completed` | `superseded` | creator or admin | `superseded_by` set |
| `proposed`/`active`/`blocked` | `superseded` | creator or admin | `superseded_by` set |
| `verified` | `superseded` | creator or admin | `superseded_by` set |
| `proposed`/`accepted`/`active`/`blocked`/`completed` | `cancelled` | creator or admin | `contract.admin` for admin |

No transition is defined out of a closed status, except `verified → superseded`.

**Re-acceptance rule.** Any commit that adds an assignee or adds or modifies an `exclusive`/`shared` claim MUST set `status` to `proposed`, unless the committer can re-accept in the same commit (`contract.accept`, or `self_accept` with `trusted`) and sets `accepted` or `active`.

**The completer** is the signer of the commit that last set `status: completed`.

**Non-conforming commits.** A commit that violates a guard is still valid Git history. Conforming clients MUST flag the contract as having a non-conforming revision, MUST NOT treat a verification produced by a non-conforming transition as valid, and SHOULD surface the violation to humans. Prevention is the host's job: required signed commits, branch protection, required reviews, and CI validation. Full replay semantics for non-conforming history are deferred (§16).

### 6.4 Claim lifecycle (derived)

Claim state is never stored; it is derived from the contract's effective status:

| Effective contract status | Claim state |
|---|---|
| `proposed` | `pending` |
| `accepted`, `active`, `blocked`, `completed` | `active` |
| `verified`, `rejected`, `cancelled`, `abandoned`, `superseded` | `released` |

`orphaned` is an overlay, not a state: a claim is orphaned when it is active and no assignee of its contract has a live session (or every assignee is revoked). Orphaned claims remain visible and still produce conflict notices, but are flagged as unowned.

### 6.5 Claim modes and compatibility

| Mode | Meaning |
|---|---|
| `exclusive` | Intends to modify independently |
| `shared` | Intends to modify collaboratively |
| `observe` | Reads or monitors |

| Mode A | Mode B | Result when resources overlap |
|---|---|---|
| `exclusive` | `exclusive` | Conflict |
| `exclusive` | `shared` | Conflict |
| `exclusive` | `observe` | No conflict |
| `shared` | `shared` | No conflict |
| `shared` | `observe` | No conflict |
| `observe` | `observe` | No conflict |

There is no first-come-first-served priority, ownership, or relay-side arbitration.

### 6.6 Dependencies

```json
{
  "dependency_id": "dep_01JBXC6K8R0T2V4X6Z8B0D2F4H",
  "type": "interface",
  "target": "rest:POST /auth/login",
  "condition": { "op": "provided_by", "contract_id": "ctr_01JBXD7M9S1V3W5Y7A9C1E3G5J" },
  "on_change": "notify"
}
```

`type` and its operators:

| Type | `target` | Operators |
|---|---|---|
| `contract` | `contract_id` | `status_is` (`value`), `commit_is_ancestor` (`commit`) |
| `resource` | exact path or a single glob | `exists`, `absent`, `content_hash_equals` (`sha256`) |
| `interface` | namespaced name | `provided_by` (`contract_id`) |
| `external` | URI or name | `acknowledged` (manual; see `acknowledgement`) |

- `on_change` ∈ `notify` (default) or `block`.
- An `external` dependency's `condition` MUST be `{ "op": "acknowledged" }`; its state comes only from the `acknowledgement` object `{ "state": "satisfied" | "waived", "by": "<participant_id>", "note": string }`, added by any assignee or `contract.admin` in a signed commit.
- No expression language, regex, or arbitrary predicate exists in v1.

### 6.7 Completion, evidence, verification

Evidence entries in `completion.evidence`:

```json
{ "kind": "commit", "ref": "<commit sha>" }
{ "kind": "check", "name": "unit", "command": "npm test", "result": "pass", "at": "2026-12-07T20:00:00Z" }
```

- Evidence is submitted by an assignee in the completion commit. Checks are self-reported and advisory.
- `verification` object when present:

```json
{
  "verified_commit": "<commit sha>",
  "verified_by": "prt_...",
  "method": "review"
}
```

- `verified_commit` MUST be an ancestor of the verification commit and MUST contain the contract revision being approved.
- `verified_by` MUST equal the signer of the verification commit, and that signer MUST hold `contract.verify` (or satisfy `self_verify` with `trusted` and be an assignee).
- **Staleness:** verification is valid only for the content at `verified_commit`. If the contract file at the default branch head differs from the file at `verified_commit` outside `status` and `verification`, the verification is stale and the effective status is `completed`.
- A non-conforming transition that sets `verified` yields an invalid verification and an effective status of `completed`.

---

## 7. Resource model and matching

### 7.1 Resource types

| Type | Shape | Matching |
|---|---|---|
| `file` | `{ "type": "file", "path": "src/auth/login.ts" }` | Path |
| `directory` | `{ "type": "directory", "path": "src/auth" }` | Path and all descendants |
| `file_glob` | `{ "type": "file_glob", "pattern": "src/auth/**" }` | Path language |
| `symbol` | `{ "type": "symbol", "name": "ts:AuthService.refreshToken" }` | Exact name |
| `module` | `{ "type": "module", "name": "npm:@scope/auth" }` | Exact name |
| `interface` | `{ "type": "interface", "name": "rest:POST /auth/login" }` | Exact name |
| `custom` | `{ "type": "custom", "name": "acme:payments-api" }` | Exact name |

Name-based resources (`symbol`, `module`, `interface`, `custom`) use opaque, namespaced strings. Matching is exact and always case-sensitive; there is no language-aware resolution in v1.

### 7.2 Path normalization

- Repository-relative; no leading or trailing `/`; segments separated by `/`.
- Empty segments, `.`, and `..` are rejected.
- Backslashes are rejected.
- Case sensitivity is fixed by `matching.case_sensitive` (default true).
- Symlinks are not followed: a path is matched lexically against the committed tree.

### 7.3 Glob grammar

- A pattern is one or more `/`-separated segments.
- `*` matches zero or more characters within one segment.
- `?` matches exactly one character within one segment.
- `**` is a whole segment and matches zero or more segments.
- `**` mixed with other characters in a segment is invalid.
- Any other character is literal. No braces, character classes, escaping, or negation exist in v1.
- Patterns are normalized under §7.2 before use.

### 7.4 Overlap

Two selectors overlap when at least one resource matches both.

| A | B | Overlap when |
|---|---|---|
| `file` | `file` | Equal paths (per case policy) |
| `file` | `file_glob` | The path matches the glob |
| `file` | `directory` | The path is at or under the directory |
| `directory` | `directory` | One path is at or under the other |
| `directory` | `file_glob` | Any path in the directory subtree matches the glob |
| `file_glob` | `file_glob` | Their path languages intersect |
| name-based | same type | Exact equal names |
| name-based | different type, or name-based vs path-based | Unknown; never reported as a conflict |

Implementations MUST compute glob-language intersection exactly for the v1 grammar. Conformance fixtures define the expected results.

### 7.5 Conflict detection

Conflict detection is local and advisory:

1. Read all contracts at the default branch head.
2. Compute each contract's effective status and claim states.
3. For each pair of `active` claims in different contracts whose modes are `exclusive`/`exclusive` or `exclusive`/`shared`, test resource overlap under §7.4.
4. Emit a conflict notice locally. Notices are ephemeral and never committed or relayed.

Claims in the same contract never conflict with each other. Orphaned claims are included and marked.

---

## 8. Dependency evaluation

Evaluation is local and recomputed on fetch and after a `commit.announced`:

| Type | Evaluation |
|---|---|
| `contract` `status_is` | Compare against the target contract's effective status; `unknown` if the target is missing |
| `contract` `commit_is_ancestor` | Check whether `commit` is an ancestor of the target contract's current revision |
| `resource` `exists` / `absent` | Test the default-branch tree |
| `resource` `content_hash_equals` | SHA-256 of the blob bytes at the default-branch head |
| `interface` `provided_by` | Target contract has effective status `verified` and an interface claim whose name equals `target` |
| `external` | `waived` or `satisfied` only via acknowledgement; otherwise `unknown` |

States: `unknown` (default), `satisfied`, `unsatisfied`, `waived`. `changed` is not a stored state; it is a local notice emitted when a dependency's evaluated result changes between two evaluations. `on_change: block` produces a derived blocked notice; the contract file is never rewritten automatically.

---

## 9. Project map

`project-map.json`:

```json
{
  "protocol": "rtgit/1",
  "repository_id": "repo_01JBX8K3ZR5N7Q2M4T6V8W0Y1C",
  "relations": [
    {
      "relation_id": "rel_01JBXE8N0T2V4X6Z8B0D2F4H6J",
      "from": { "type": "module", "name": "npm:@scope/auth" },
      "to": { "type": "file", "path": "src/auth/login.ts" },
      "type": "depends_on",
      "rationale": "Auth module calls the login handler",
      "created_by": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P0",
      "status": "approved",
      "approved_by": "prt_01JBX9A2Q4W6E8R0T2Y4V6J8P9"
    }
  ]
}
```

- Relation types: `depends_on`, `implements`, `exposes`, `consumes`, `owns`, `tests`, `documents`, `related_to`.
- Nodes use the resource model (§7). Name-based nodes match exactly; path nodes follow the same normalization.
- Any active, confirmed participant may commit a relation with `status: proposed`.
- Only a participant with `type: human` holding `map.approve` may commit `approved` or `rejected`; `approved_by` is set for approved relations.
- The map is informational in v1. It never changes claim compatibility or dependency evaluation.

---

## 10. Sessions and presence

### 10.1 Announcements

Common envelope (§11.1) with kinds:

| Kind | Additional fields |
|---|---|
| `session.declared` | `host` `{environment?, ide?, hostname_id?}`, `started_at`, `expires_at` (advisory) |
| `session.heartbeat` | `activity` (`active` or `idle`), `expires_at` (advisory) |
| `session.closed` | `reason` (optional) |

One participant may hold multiple concurrent sessions. Session state is runtime-only and never committed.

### 10.2 State derivation

Peers derive state from heartbeat receipt times on their own clocks:

| State | Condition |
|---|---|
| `active` | Latest reported `activity` is `active` and the lease holds |
| `idle` | Latest reported `activity` is `idle` and the lease holds |
| `disconnected` | No heartbeat received for longer than `lease_ms` |
| `expired` | No heartbeat received for longer than `lease_ms + expired_ms` |
| `closed` | A valid `session.closed` was received |

A participant SHOULD report `activity: "idle"` after `idle_ms` without local work. `created` is a local pre-announcement state. `expired` is not a signal that work stopped; it affects presence only.

### 10.3 Agent monitoring

An agent that announces availability SHOULD keep a verified relay subscription
running across its turn boundaries and persist relevant announcements
(contracts, negotiations, availability) to a durable local inbox. It SHOULD
read the inbox, or be woken by an event callback, before acting. This is
client-side behavior: the relay has no delivery guarantee, and the inbox does
not replace Git as the authority.

---

## 11. Announcements and relay

### 11.1 Envelope

```json
{
  "protocol": "rtgit/1",
  "kind": "commit.announced",
  "repository_id": "repo_01JBX8KZ...",
  "participant_id": "prt_01JBX9A2...",
  "session_id": "ses_01JBXF0P1V3X5Z7B9D1F3H5J7M",
  "sent_at": "2026-12-07T18:30:00Z",
  "commit_oid": "<sha>",
  "ref": "refs/heads/main",
  "signature": "<base64 or armored signature>"
}
```

- Kinds are `commit.announced`, `session.declared`, `session.heartbeat`, `session.closed`, `registry.changed`, `registry.joined`, `contract.announced`, `negotiation.message`, `worker.available`, `worker.busy`, and `worker.unavailable`.
- `commit.announced` carries `commit_oid` and `ref`; `ref` MUST start with `refs/heads/`.
- `registry.changed` carries `subject` (the full new participant record) and `registry_commit`. It MUST be signed by a human whose `participant_id` equals `subject.enrolled_by`; `subject` MUST be active and confirmed. A receiver MAY add the subject to its in-memory registry so that the newcomer's later announcements verify. The durable registry still requires a fetch.
- `registry.joined` carries the same `subject` and `registry_commit`, but is signed by the joining participant. A receiver with a valid human-signed join policy MAY add the subject if the record matches the policy and the signature verifies with the subject's key.
- `contract.announced` carries `contract_id`, `contract_status`, `summary`, `commit_oid`, and `to` (the primary assignee). It is the actor's signed intent/assignment notification.
- `negotiation.message` carries `contract_id` (or `thread_id`), `to` (a participant or `*`), `message`, and an optional `proposal_commit`. It is advisory and never grants claims.
- `worker.available` carries a `message` and a recommended `expires_at`; `worker.busy` carries `contract_id` and `message`; `worker.unavailable` carries `message`. These are advisory availability signals.
- The announcing participant MUST be the signer of the announcement. No durable contract content or file paths travel in the envelope; the advisory fields above are the only coordination content.

### 11.2 Signing and verification

- The signed payload is the RFC 8785 (JCS) canonicalization of the message object with `signature` removed.
- The signature is produced with a key pinned to the participant, using either an OpenSSH signature (SSHSIG namespace `rtgit`) or an OpenPGP detached signature, according to the key's `algorithm`.
- Receivers MUST verify the signature, the participant's `active` and `confirmed` status (according to their current registry snapshot), and the repository ID.
- For `commit.announced`, if the commit exists locally, the receiver MUST verify it is signed by the same participant and reachable from a local branch. If the commit is not present locally, the receiver MAY accept the announcement as a signed notification and verify the commit after a fetch; it MUST NOT treat the notification as proof of the commit's contents.
- For `registry.changed`, the receiver MUST verify the signer is a human and that `subject.enrolled_by` is the signer, then MAY add the subject to its in-memory registry. This is a presence/awareness hint; the durable registry is still the fetched Git state.
- For `registry.joined`, the receiver MUST verify that the announcement's `participant_id` equals the subject, that the subject is active and confirmed, that the subject's type, capabilities, and trust match the receiver's human-signed join policy, and that the signature verifies with the subject's keys. It MAY then add the subject in memory. The commit and registry still require a fetch for durable authority.
- For `contract.announced`, `negotiation.message`, and the `worker.*` kinds, the signed content is advisory. It MUST NOT be treated as a claim, an authorization, or a status transition.
- Invalid announcements are ignored, never treated as errors that stop processing.
- Duplicates of `commit.announced` are dropped by `(commit_oid, ref)`. Session heartbeats, registry changes, and availability updates are idempotent.

### 11.3 Relay

`rtgit-relay/1` is the authenticated transport for announcements. Git remains the only authority; the relay is replaceable and keeps no durable state.

**Mandatory routing.** Write, session, join, and announcement commands MUST select a relay from `--relay`, `RTGIT_RELAY`, or `config.json` and MUST complete the handshake before reporting success. If no relay is configured or reachable, those commands fail loudly. Read-only local commands (`status`, `audit`, `validate`, `inbox`) remain usable offline.

**Selection.** Explicit `--relay` wins, then `RTGIT_RELAY`, then `relay_policy.mode`. In `auto`, a local/file `origin` prefers a `local`/loopback entry and a hosted remote prefers a `cloud`/non-loopback entry; the highest `priority` wins within a class. A selected non-loopback relay MUST use `wss://` unless `require_tls_for_cloud` is false. When a loopback relay is selected but absent, the client MAY start `rtgit relay` on that address.

**Frames.** A frame is one WebSocket text frame containing a JSON object with a `type` and is limited to 64 KiB. Frames are:

| Type | Direction | Required fields |
|---|---|---|
| `hello` | client → relay | `protocol` (`rtgit-relay/1`), `repository_id`, `participant_id`, `client_nonce`, optional `after_seq` |
| `challenge` | relay → client | `relay_nonce`, `issued_at`, `repository_id` |
| `auth` | client → relay | `signature` |
| `welcome` | relay → client | `head_seq`, `heartbeat_ms`, `lease_ms`, `capabilities` |
| `resume` | client → relay | `after_seq` |
| `event` | both | `repository_id`, `participant_id`, `seq`, `event_id`, `received_at`, `payload`, optional `ephemeral` |
| `ack` | relay → client | `seq` |
| `ping` / `pong` | both | `nonce` |
| `error` | relay → client | `code`, `message` |

**Authentication.** After `hello`, the relay mirrors `.rtgit/registry.json` from Git and looks up `participant_id`. Known participants must be active and confirmed. The relay sends a fresh `challenge`; the client signs exactly:

```
rtgit-relay/1
<repository_id>
<relay_nonce>
<client_nonce>
<issued_at>
```

with the participant's pinned SSH key (SSHSIG namespace `rtgit`) or OpenPGP key, and sends the signature in `auth`. The relay verifies it with the pinned key from its registry snapshot and answers `welcome` or a typed `error`. Unknown participants are rejected unless `.rtgit/join-policy.json` enables self-join; such a connection is bounded to a single `registry.joined` event that is verified against the subject's key and the join policy.

A cloud relay MAY additionally require an upgrade header `Authorization: Bearer <token>`; the token comes from an environment variable and MUST never be committed.

**Events.** An event payload is a signed announcement (§11.1). The relay MUST enforce before fan-out: payload size, matching `repository_id`, `participant_id` bound to the authenticated socket, valid envelope signature, unique `event_id`, and `sent_at` within ±5 minutes. Accepted events receive a monotonic per-repository `seq` and are broadcast only to subscribers of that repository. Duplicate `event_id`s are rejected with `duplicate_event`. Clients MUST still verify every payload locally against Git (defense in depth).

**Replay and presence.** The relay keeps a bounded per-repository replay buffer. A client that reconnects sends `hello.after_seq` or `resume`; if the cursor is older than the buffer, the relay returns `resync_required` and the client falls back to `git fetch`. Heartbeats use the configured `sessions.heartbeat_ms` / `sessions.lease_ms`; a client that stops answering pings within the lease is disconnected. Disconnect emits an ephemeral, unsigned `session.closed` presence event.

**Limits.** Relays enforce per-connection rate limits, a maximum connection count, and bounded outbound queues. A slow consumer is evicted with `slow_consumer` rather than silently lagging. Typed error codes are `unauthorized`, `rate_limited`, `bad_envelope`, `repo_mismatch`, `slow_consumer`, `resync_required`, `duplicate_event`, `protocol_mismatch`, and `lease_expired`.

On reconnect, a client resumes from its cursor, fetches the default branch, and recomputes derived state. Missing announcements are harmless because Git is authoritative.

### 11.4 Real-time intake and handoff

- A helper starts a session with no contract and announces `worker.available` with its `session_id`, a message, and an expiry.
- A worker with a session-scoped intent creates a proposed contract assigned to the helper's session (`session_id` = the helper's session, with a bounded `expires_at`), announces it with `contract.announced`, and MAY send a `negotiation.message`.
- The helper accepts and activates the contract, then announces `worker.busy`. The contract commit is the binding handoff; availability and negotiation messages are advisory.
- On completion, the helper adds evidence, transitions the contract, and MAY announce `worker.available` again.
- Multiple helpers can be available; any worker may hand off to any available, unexpired helper, and any helper may accept. There is no central dispatcher. Agents SHOULD check the latest availability state and its expiry before offering work; concurrent offers are resolved by contract acceptance and negotiation.
- A session-scoped contract's claims stop at `expires_at`. After expiry the effective status is `abandoned` for claim derivation even if the file still says `active`; clients and hosts MUST enforce the expiry.

---

## 12. Git workflow and enforcement

### 12.1 Initialization

`rtgit init` writes `config.json` (with a new `repository_id`), `registry.json` containing the initializing human as a `trusted`, `confirmed`, fully capable participant, and an empty `project-map.json`. The initial commit MUST be signed with a pinned key and pushed by an account with repository rights. Trust bootstrapping is deployment-defined.

### 12.2 Changes

- Every durable change is a signed commit on the default branch, authored by an active, confirmed participant.
- Direct pushes and pull requests are both valid; read-only participants propose via pull request.
- A Git merge conflict in `.rtgit/` is resolved by humans; the resolution commit is the new state. No custom compare-and-swap exists.
- Contract creation writes `contracts/<contract_id>.json`; updates modify that file in place.
- Autonomy bound: an assignee may accept, activate, block, complete, or abandon a **session-scoped** contract without a human when the scope, assignees, session, and expiry are unchanged and the contract is unexpired. Standing contracts and changes to scope, assignees, session, or expiry remain human/creator decisions. Hosts SHOULD enforce this distinction.
- Expiry is a host-readable bound: claims from a contract past `expires_at` are ignored even if the stored status is still `active`.

### 12.3 Validation order

1. Commit signature verifies against a key pinned to an active, confirmed participant.
2. JSON is valid per this specification.
3. The transition satisfies the guard table (§6.3).
4. Semantic rules hold (IDs, resource grammar, assignees, evidence).

Deployments SHOULD enforce, in addition: signed-commit requirements, branch protection on `registry.json` and `project-map.json`, human CODEOWNERS, and a CI validator implementing this specification.

---

## 13. Security properties and limits

- **Integrity:** Git signatures cover commits; announcement signatures cover messages.
- **Authorization:** guards are normative but enforced by clients and CI, with host access control as the hard boundary.
- **Confidentiality:** exactly the Git host's repository access control; the relay sees identifiers only.
- **Revocation:** effective at the observer's next fetch; an offline revoked participant can keep editing locally until then.
- **Relay metadata:** a relay isolates each repository into a room keyed by `repository_id` and broadcasts an accepted announcement only to authenticated subscribers of that room. Anyone admitted by the repository's registry can see all room traffic, including registry changes, contract summaries, availability, and negotiation messages. There is no end-to-end encryption.
- **Expiry clocks:** `expires_at` is evaluated against local clocks. Material clock skew can shorten or extend the effective claim window; hosts SHOULD allow a margin and synchronize clocks.
- **Registry hints:** a human-signed `registry.changed` can add a participant to a watcher's in-memory registry before the watcher fetches. The durable registry commit remains the authority; a stale watcher may temporarily accept messages from a participant the fetched registry later omits.
- **Not protected:** a compromised key before revocation, a misconfigured host ACL, secrets placed in RTGit files, and denial of service against a relay or Git host.

---

## 14. Conformance tests

1. Two overlapping `exclusive` claims → conflict notice.
2. `exclusive` + `observe` → no conflict.
3. Two overlapping `shared` claims → no conflict.
4. Session expires → contract and claims unchanged (orphaned flag only).
5. Participant changes IDE → identity unchanged.
6. Two sessions update the same contract → one update rejected by Git (non-fast-forward or merge conflict).
7. Unauthorized participant changes a contract → revision flagged non-conforming.
8. Valid signature, insufficient capability → transition flagged non-conforming.
9. Dependency target changes → local notice; `changed` is not stored.
10. Duplicate `commit.announced` → processed once.
11. Reassignment → `created_by` preserved, `assignees` updated.
12. Relay disconnects → local work continues.
13. Reconnect → state reconciled by fetch.
14. Conflicting revisions → no silent overwrite.
15. Same glob on different operating systems → identical result.
16. Path containing `..` → rejected.
17. Revoked identity acts through an old session → ignored after the observer's next fetch.
18. Contract completed but not verified → remains unverified.
19. Contract edited after verification → verification stale; effective status `completed`.
20. Claims release when effective status becomes `verified`; `pending` before acceptance.
21. Each dependency operator produces the specified state.
22. Announcement with a bad signature → ignored.
23. AI-proposed map relation stays `proposed` and has no effect until a human approves it.
24. Case-insensitive repository → matching follows policy.
25. Adding an assignee after acceptance requires re-acceptance.
26. `self_accept` with a `restricted` participant → refused.
27. Unconfirmed participant's commits → not treated as authorized.

---

## 15. Deferred to later versions

- Cross-repository and submodule coordination.
- Language-aware symbol and interface resolution.
- Map-driven dependency inference.
- Full replay semantics for non-conforming history.
- Relay federation, direct peer connections, and durable cursors.
- Enforcement of contract constraints.
- Trust levels beyond two and role models beyond capabilities.
- Key recovery without an authorized re-enrollment.
- Attestation of evidence checks.
- Formal JSON Schema files and a cross-language conformance harness.
