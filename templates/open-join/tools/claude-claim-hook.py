#!/usr/bin/env python3
"""Claude Code PreToolUse hook: deny writes outside the agent's claims.

Install via .claude/settings.json. Reads the hook event JSON on stdin,
resolves the target path inside the repository, and exits 2 with a reason
when a participant tries to write with a human key or to a path not covered
by an active exclusive/shared claim.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rtgit_claims as claims  # noqa: E402

WRITE_TOOLS = {"Write", "Edit", "MultiEdit", "NotebookEdit"}


def deny(reason):
    print(reason, file=sys.stderr)
    sys.exit(2)


def projected_content(root, relative, tool, tool_input):
    """Best-effort content the tool would write, for contract validation."""
    path = root / relative
    if tool == "Write":
        return tool_input.get("content")
    try:
        content = path.read_text(encoding="utf-8")
    except Exception:
        return None
    if tool == "Edit":
        edits = [tool_input]
    elif tool == "MultiEdit":
        edits = tool_input.get("edits") or []
    else:
        return None
    for edit in edits:
        old = edit.get("old_string")
        new = edit.get("new_string")
        if old is None or new is None:
            return None
        if edit.get("replace_all"):
            if old not in content:
                return None
            content = content.replace(old, new)
        else:
            if content.count(old) != 1:
                return None
            content = content.replace(old, new, 1)
    return content


def main():
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    tool = event.get("tool_name", "")
    if tool not in WRITE_TOOLS:
        return 0
    tool_input = event.get("tool_input") or {}
    target = tool_input.get("file_path") or tool_input.get("notebook_path")
    if not target:
        return 0

    project = Path(os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()).resolve()
    result = subprocess.run(
        ["git", "-C", str(project), "rev-parse", "--show-toplevel"],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        return 0
    root = Path(result.stdout.strip()).resolve()

    candidate = Path(target)
    if not candidate.is_absolute():
        candidate = project / candidate
    try:
        relative = candidate.resolve().relative_to(root).as_posix()
    except Exception:
        return 0

    rtgit_dir = root / ".rtgit"
    registry = claims.registry(rtgit_dir)
    _, fingerprint = claims.actor_from_git(root)
    actor = claims.participant_for(registry, fingerprint)
    if actor is None:
        deny(
            "RTGit: no enrolled participant matches git user.signingkey. "
            "Configure the key enrolled in .rtgit/registry.json before writing."
        )
    if actor.get("status") != "active" or not actor.get("confirmed"):
        deny("RTGit: the signing participant is not active and confirmed.")
    if actor.get("type") == "human":
        deny(
            "RTGit: git user.signingkey belongs to human participant %s (%s). "
            "AI agents running in Claude Code may not bypass contracts using a human key. "
            "Run `rtgit join --name claude` to enroll your own key, then claim an active "
            "contract before editing."
            % (actor.get("name", "unknown"), actor["participant_id"])
        )

    participant_id = actor["participant_id"]
    if relative.startswith(".rtgit/"):
        if relative == ".rtgit/registry.json":
            deny(
                "RTGit: only a human may change the registry. Enrollment "
                "acknowledgment commits are made with the git CLI, not file tools."
            )
        if relative.startswith(".rtgit/contracts/"):
            content = projected_content(root, relative, tool, tool_input)
            if content is None:
                deny(
                    "RTGit: cannot verify this contract change. Write the complete "
                    "proposed contract file instead of a partial edit."
                )
            try:
                contract = json.loads(content)
            except Exception:
                deny("RTGit: the contract change is not valid JSON.")
            if contract.get("status") != "proposed":
                deny(
                    "RTGit: agents may only write proposed contracts; a human must "
                    "activate or change %s."
                    % contract.get("contract_id", relative)
                )
            if (
                participant_id not in contract.get("assignees", [])
                and contract.get("created_by") != participant_id
            ):
                deny(
                    "RTGit: %s is not the creator or an assignee of this contract."
                    % participant_id
                )
            return 0
        deny(
            "RTGit: agents may not change %s; only the enrollment acknowledgment "
            "and proposed contracts are allowed." % relative
        )

    if claims.claim_covering(
        participant_id,
        relative,
        claims.contracts(rtgit_dir),
        claims.case_sensitive(rtgit_dir),
    ) is None:
        deny(
            "RTGit: no active exclusive/shared claim covers %s for %s. "
            "Create or activate a contract that claims this path before editing."
            % (relative, participant_id)
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
