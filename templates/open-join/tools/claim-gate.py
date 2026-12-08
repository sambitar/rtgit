#!/usr/bin/env python3
"""Deny commits that edit paths without an active claim.

Two modes:

  --base <ref> --head <ref>   verify every non-merge commit in the range:
                              signed by an enrolled participant, and each
                              changed path covered by that participant's
                              active exclusive/shared claim.

  --staged                    cooperative pre-commit backstop: check the
                              staged paths against the current Git signing
                              key's participant. Humans are trusted to edit
                              any path; AI/automation participants are not.

An agent may change only two things under `.rtgit/`: its own enrollment
acknowledgment (its `confirmed` false -> true, nothing else), and contracts it
created or is assigned to. Standing contracts an agent touches must stay
`proposed`; only a human activates them. Session-scoped contracts (both
`session_id` and `expires_at`) may be accepted, activated, blocked, completed,
or abandoned by an assignee as long as scope, assignees, session, and expiry
are unchanged and the contract is not expired. The creator may revise scope
only by leaving the contract `proposed` for re-acceptance. An assignee may add
completion evidence; evidence is not a scope change. Every other `.rtgit/`
path requires a human signer. A human participant may edit any path (trusted
governance); agents must hold a claim for code paths.
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rtgit_claims as claims  # noqa: E402


def run(root, args):
    return subprocess.run(
        args, cwd=str(root), capture_output=True, text=True, check=False
    )


def show_json(root, source, path):
    """Read a JSON file from a commit, or from the index when source is empty."""
    spec = "%s:%s" % (source, path) if source else ":%s" % path
    result = run(root, ["git", "show", spec])
    if result.returncode != 0:
        return None
    try:
        return json.loads(result.stdout)
    except Exception:
        return None


def registry_map(data):
    return {
        participant.get("participant_id"): participant
        for participant in (data or {}).get("participants", [])
    }


def self_ack_allowed(root, source, participant_id):
    """An agent may only flip its own `confirmed` from false to true."""
    parent = source + "^" if source else "HEAD"
    old = registry_map(show_json(root, parent, ".rtgit/registry.json"))
    new = registry_map(show_json(root, source, ".rtgit/registry.json"))
    if not old or not new or set(old) != set(new):
        return False
    for pid, record in old.items():
        if pid != participant_id and new.get(pid) != record:
            return False
    before = dict(old.get(participant_id) or {})
    after = dict(new.get(participant_id) or {})
    if not before or before.get("confirmed") is not False:
        return False
    if after.get("confirmed") is not True:
        return False
    before["confirmed"] = False
    after["confirmed"] = False
    return before == after


JOIN_POLICY = ".rtgit/join-policy.json"

GOVERNANCE_FIELDS = (
    "protocol",
    "contract_id",
    "repository_id",
    "created_by",
    "assignees",
    "intent",
    "scope",
    "dependencies",
    "constraints",
    "session_id",
    "expires_at",
    "superseded_by",
)

ALLOWED_TRANSITIONS = {
    ("proposed", "accepted"),
    ("proposed", "rejected"),
    ("accepted", "active"),
    ("accepted", "blocked"),
    ("accepted", "abandoned"),
    ("blocked", "active"),
    ("active", "blocked"),
    ("active", "completed"),
    ("active", "abandoned"),
}


def session_scoped(contract):
    return bool(contract.get("session_id") and contract.get("expires_at"))


def join_policy(root, source):
    policy = show_json(root, source, JOIN_POLICY)
    return policy if isinstance(policy, dict) else None


def self_enroll_allowed(root, source, actor, fingerprint):
    """A new agent may add itself only under a human-signed open join policy."""
    policy = join_policy(root, source)
    if not policy or policy.get("agent_self_enroll") is not True:
        return False
    if not actor or not fingerprint:
        return False
    participant_id = actor.get("participant_id")
    if not participant_id:
        return False

    parent = source + "^" if source else "HEAD"
    old = registry_map(show_json(root, parent, ".rtgit/registry.json"))
    new = registry_map(show_json(root, source, ".rtgit/registry.json"))
    if not new or participant_id in old:
        return False
    if set(new) != set(old) | {participant_id}:
        return False
    for pid, record in old.items():
        if new.get(pid) != record:
            return False

    record = new[participant_id]
    allowed_types = policy.get("allowed_types") or []
    if record.get("type") not in allowed_types:
        return False
    if record.get("status") != "active" or record.get("confirmed") is not False:
        return False
    if record.get("trust") != policy.get("trust"):
        return False
    capabilities = policy.get("capabilities") or []
    if not set(record.get("capabilities") or []).issubset(set(capabilities)):
        return False
    keys = record.get("keys") or []
    if not keys:
        return False
    if not any(
        key.get("algorithm") == "ssh"
        and key.get("fingerprint") == fingerprint
        for key in keys
    ):
        return False
    human_ids = {
        pid
        for pid, participant in new.items()
        if participant.get("type") == "human"
    }
    return record.get("enrolled_by") in human_ids


def claimable_open(old, new, participant_id):
    if old.get("status") != "proposed" or new.get("status") != "proposed":
        return False
    if old.get("assignees") not in ([], None) or new.get("assignees") != [participant_id]:
        return False
    if set(old) != set(new):
        return False
    return all(old.get(key) == new.get(key) for key in old if key != "assignees")


def can_claim(root, source, participant_id, contract):
    registry = show_json(root, source, ".rtgit/registry.json") or {}
    participant = next(
        (
            item
            for item in registry.get("participants", [])
            if item.get("participant_id") == participant_id
        ),
        None,
    )
    if participant is None:
        return False
    if participant.get("status") != "active" or participant.get("confirmed") is not True:
        return False
    capabilities = set(participant.get("capabilities") or [])
    if "contract.accept" not in capabilities:
        return False
    claims = contract.get("scope", {}).get("claims", [])
    if any(claim.get("mode") != "observe" for claim in claims):
        return "code.write" in capabilities
    return True


def evidence_policy_error(root, source, contract):
    if contract.get("status") not in ("completed", "verified"):
        return None
    config = show_json(root, source, ".rtgit/config.json") or {}
    required = (
        config.get("policy", {}).get("require_test_evidence") is True
        or contract.get("constraints", {}).get("require_test_evidence") is True
    )
    if not required:
        return None
    evidence = contract.get("completion", {}).get("evidence", [])
    passing = any(
        item.get("kind") == "check" and item.get("result") == "pass"
        for item in evidence
    )
    if not passing:
        return "completed requires a passing test/check evidence entry"
    return None


def contract_change_error(root, source, path, participant_id):
    new = show_json(root, source, path)
    if new is None:
        return "%s: cannot read the contract file" % path
    policy_error = evidence_policy_error(root, source, new)
    if policy_error:
        return "%s: %s" % (path, policy_error)
    parent_source = source + "^" if source else "HEAD"
    old = show_json(root, parent_source, path)
    if old is None:
        if new.get("status") != "proposed":
            return "%s: agents may only add proposed contracts" % path
        if new.get("created_by") != participant_id:
            return "%s: %s is not the creator" % (path, participant_id)
        return None

    is_assignee = participant_id in new.get("assignees", [])
    is_creator = new.get("created_by") == participant_id
    if old.get("created_by") != new.get("created_by"):
        return "%s: created_by is immutable" % path

    # Pull mode: an eligible agent may claim a proposed contract that has no
    # assignees. The only permitted change is [ ] -> [actor] while proposed.
    if claimable_open(old, new, participant_id) and can_claim(root, source, participant_id, new):
        return None
    governance_changed = any(old.get(key) != new.get(key) for key in GOVERNANCE_FIELDS)
    if governance_changed:
        if not is_creator:
            return (
                "%s: only the creator may change scope, assignees, session, "
                "or other contract fields" % path
            )
        if new.get("status") != "proposed":
            return "%s: contract field changes must leave the status proposed" % path
        return None

    if not (is_creator or is_assignee):
        return "%s: %s is not the creator or an assignee" % (path, participant_id)
    if new.get("status") == "proposed":
        return None
    if not session_scoped(new):
        return "%s: standing contracts may only be changed by a human" % path
    if new.get("status") == old.get("status"):
        return None
    transition = (old.get("status"), new.get("status"))
    if transition not in ALLOWED_TRANSITIONS:
        return "%s: transition %s -> %s is not allowed for an agent" % (
            path,
            old.get("status"),
            new.get("status"),
        )
    if new.get("status") in ("accepted", "active") and claims.contract_expired(new):
        return "%s: the session contract has expired" % path
    return None


def main():
    parser = argparse.ArgumentParser(description="RTGit claim gate")
    parser.add_argument("--repo", default=".")
    parser.add_argument("--rtgit-dir")
    parser.add_argument("--base")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--staged", action="store_true")
    args = parser.parse_args()

    root = Path(args.repo).resolve()
    rtgit_dir = (
        Path(args.rtgit_dir).resolve()
        if args.rtgit_dir
        else (root / ".rtgit").resolve()
    )
    registry = claims.registry(rtgit_dir)
    contract_list = claims.contracts(rtgit_dir)
    cs = claims.case_sensitive(rtgit_dir)
    violations = []

    if not registry:
        print("claim gate: no .rtgit/registry.json", file=sys.stderr)
        return 2

    allowed = claims.allowed_signers_file(registry)

    def check_actor(actor, paths, source, fingerprint=""):
        if actor is None:
            violations.append("no enrolled participant for the signing key")
            return
        participant_id = actor.get("participant_id", "?")
        if actor.get("status") != "active" or not actor.get("confirmed"):
            violations.append("%s is not an active, confirmed participant" % participant_id)
            return
        if actor.get("type") == "human":
            return
        for path in paths:
            if path.startswith(".rtgit/"):
                if path == ".rtgit/registry.json":
                    if not (
                        self_ack_allowed(root, source, participant_id)
                        or self_enroll_allowed(root, source, actor, fingerprint)
                    ):
                        violations.append(
                            "%s: a human must change the registry; an agent may "
                            "only acknowledge its enrollment or self-enroll under "
                            "the join policy" % path
                        )
                    continue
                if path.startswith(".rtgit/contracts/"):
                    error = contract_change_error(root, source, path, participant_id)
                    if error:
                        violations.append(error)
                    continue
                violations.append(
                    "%s: agents may not change .rtgit; only the enrollment "
                    "acknowledgment and proposed contracts are allowed" % path
                )
                continue
            if claims.claim_covering(participant_id, path, contract_list, cs) is None:
                violations.append(
                    "%s: no active exclusive/shared claim for %s" % (path, participant_id)
                )

    try:
        if args.staged:
            result = run(root, ["git", "diff", "--cached", "--name-only"])
            paths = [line for line in result.stdout.splitlines() if line]
            _, fingerprint = claims.actor_from_git(root)
            check_actor(
                claims.participant_for(registry, fingerprint), paths, "", fingerprint
            )
        else:
            range_spec = (
                "%s..%s" % (args.base, args.head) if args.base else args.head
            )
            result = run(root, ["git", "rev-list", "--no-merges", range_spec])
            if result.returncode != 0:
                print(result.stderr.strip() or "claim gate: bad revision range", file=sys.stderr)
                return 2
            commits = [line for line in result.stdout.splitlines() if line]
            for commit in commits:
                info = claims.signature_info(root, commit, allowed)
                if info is None:
                    violations.append("%s: cannot inspect signature" % commit)
                    continue
                status, principal, fingerprint = info
                if status != "G":
                    violations.append(
                        "%s: commit is not signed by a verifiable enrolled key (%s)"
                        % (commit[:12], status)
                    )
                    continue
                actor = registry.get(principal) or claims.participant_for(
                    registry, fingerprint
                )
                if actor is None:
                    violations.append("%s: signer is not in the registry" % commit[:12])
                    continue
                changed = run(
                    root,
                    ["git", "diff-tree", "--no-commit-id", "--name-only", "-r", "--root", commit],
                )
                paths = [line for line in changed.stdout.splitlines() if line]
                check_actor(actor, paths, commit, fingerprint)
    finally:
        try:
            os.unlink(allowed)
        except OSError:
            pass

    if violations:
        print("claim gate: %d violation(s)" % len(violations))
        for violation in violations:
            print("  - %s" % violation)
        return 1
    print("claim gate: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
