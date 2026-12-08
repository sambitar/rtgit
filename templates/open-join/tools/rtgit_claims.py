"""Shared claim matching for the RTGit enforcement scripts.

Kept dependency-free so it runs in CI, in a Git hook, and inside an agent
runtime hook without installing the Rust client.
"""

import json
import os
import subprocess
import tempfile
from datetime import datetime, timezone
from pathlib import Path


def _run(root, args):
    return subprocess.run(
        args, cwd=str(root), capture_output=True, text=True, check=False
    )


def load_json(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except Exception:
        return None


def registry(rtgit_dir):
    data = load_json(Path(rtgit_dir) / "registry.json") or {}
    return {
        participant.get("participant_id"): participant
        for participant in data.get("participants", [])
    }


def contracts(rtgit_dir):
    out = []
    directory = Path(rtgit_dir) / "contracts"
    if directory.is_dir():
        for path in sorted(directory.glob("*.json")):
            contract = load_json(path)
            if contract:
                out.append(contract)
    return out


def case_sensitive(rtgit_dir):
    config = load_json(Path(rtgit_dir) / "config.json") or {}
    return bool(config.get("matching", {}).get("case_sensitive", True))


def fold(value, case_sensitive_flag):
    return value if case_sensitive_flag else value.lower()


def valid_path(path):
    if not path or path.startswith("/") or path.endswith("/") or "\\" in path:
        return False
    return all(segment not in ("", ".", "..") for segment in path.split("/"))


def segment_match(pattern, text, cs):
    pattern = fold(pattern, cs)
    text = fold(text, cs)
    pi = ti = 0
    star = None
    mark = 0
    while ti < len(text):
        if pi < len(pattern) and pattern[pi] == "*":
            star = pi
            mark = ti
            pi += 1
        elif pi < len(pattern) and (pattern[pi] == "?" or pattern[pi] == text[ti]):
            pi += 1
            ti += 1
        elif star is not None:
            pi = star + 1
            mark += 1
            ti = mark
        else:
            return False
    while pi < len(pattern) and pattern[pi] == "*":
        pi += 1
    return pi == len(pattern)


def glob_match(pattern, path, cs):
    pattern_parts = pattern.split("/")
    path_parts = path.split("/")
    seen = set()

    def go(i, j):
        if (i, j) in seen:
            return False
        seen.add((i, j))
        if i == len(pattern_parts):
            return j == len(path_parts)
        if pattern_parts[i] == "**":
            if go(i + 1, j):
                return True
            return j < len(path_parts) and go(i, j + 1)
        if j >= len(path_parts):
            return False
        return segment_match(pattern_parts[i], path_parts[j], cs) and go(i + 1, j + 1)

    return go(0, 0)


def resource_matches(resource, path, cs):
    if not isinstance(resource, dict):
        return False
    kind = resource.get("type")
    if kind == "file":
        return fold(resource.get("path", ""), cs) == fold(path, cs)
    if kind == "directory":
        directory = fold(resource.get("path", "").rstrip("/"), cs)
        candidate = fold(path, cs)
        return candidate == directory or candidate.startswith(directory + "/")
    if kind == "file_glob":
        return glob_match(resource.get("pattern", ""), path, cs)
    return False


def contract_expired(contract):
    expires_at = contract.get("expires_at")
    if not expires_at:
        return False
    try:
        deadline = datetime.fromisoformat(expires_at.replace("Z", "+00:00"))
    except Exception:
        return False
    if deadline.tzinfo is None:
        deadline = deadline.replace(tzinfo=timezone.utc)
    return deadline <= datetime.now(timezone.utc)


def claim_covering(participant_id, path, contract_list, cs):
    for contract in contract_list:
        if contract.get("status") != "active":
            continue
        if contract_expired(contract):
            continue
        if participant_id not in contract.get("assignees", []):
            continue
        for claim in contract.get("scope", {}).get("claims", []):
            if claim.get("mode") not in ("exclusive", "shared"):
                continue
            if resource_matches(claim.get("resource", {}), path, cs):
                return contract
    return None


def key_fingerprint(key_path):
    result = subprocess.run(
        ["ssh-keygen", "-lf", str(key_path)], capture_output=True, text=True
    )
    if result.returncode != 0:
        return None
    for token in result.stdout.split():
        if token.startswith("SHA256:") or token.startswith("MD5:"):
            return token
    return None


def actor_from_git(root):
    result = _run(root, ["git", "config", "user.signingkey"])
    value = result.stdout.strip()
    if not value or value.startswith("key::") or value.startswith("ssh-"):
        return None, None
    path = Path(os.path.expanduser(value))
    return value, key_fingerprint(path) if path.is_file() else None


def participant_for(registry_map, fingerprint):
    if not fingerprint:
        return None
    for participant in registry_map.values():
        for key in participant.get("keys", []):
            stored = key.get("fingerprint", "")
            if stored == fingerprint:
                return participant
            if key.get("algorithm") == "openpgp":
                normalized = "".join(ch for ch in stored.upper() if ch.isalnum())
                candidate = "".join(ch for ch in fingerprint.upper() if ch.isalnum())
                if normalized == candidate:
                    return participant
    return None


def allowed_signers_file(registry_map):
    lines = []
    for participant_id, participant in registry_map.items():
        for key in participant.get("keys", []):
            if key.get("algorithm") == "ssh":
                lines.append("%s %s" % (participant_id, key.get("key", "").strip()))
    fd, path = tempfile.mkstemp(prefix="rtgit-allowed-", suffix=".txt")
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    return path


def signature_info(root, commit, allowed):
    result = _run(
        root,
        [
            "git",
            "-c",
            "gpg.ssh.allowedSignersFile=" + allowed,
            "log",
            "-1",
            "--format=%G?%x00%GS%x00%GF",
            commit,
        ],
    )
    if result.returncode != 0:
        return None
    line = result.stdout.splitlines()[0] if result.stdout else ""
    parts = line.split("\x00")
    status = parts[0][:1] if parts and parts[0] else "N"
    principal = parts[1] if len(parts) > 1 else ""
    fingerprint = parts[2] if len(parts) > 2 else ""
    return status, principal, fingerprint
