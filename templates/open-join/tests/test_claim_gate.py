"""Tests for gate-side claim/evidence helpers."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1] / "tools"
sys.path.insert(0, str(TOOLS))
spec = importlib.util.spec_from_file_location("claim_gate", TOOLS / "claim-gate.py")
claim_gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(claim_gate)


def git(root: Path, *args: str) -> None:
    subprocess.run(
        ["git", "-C", str(root), *args],
        check=True,
        capture_output=True,
    )


class GateHelperTests(unittest.TestCase):
    def test_claimable_open_only_allows_empty_to_actor(self):
        old = {
            "status": "proposed",
            "assignees": [],
            "scope": {"claims": []},
            "intent": {"title": "Open"},
        }
        new = dict(old, assignees=["prt_agent"])
        self.assertTrue(claim_gate.claimable_open(old, new, "prt_agent"))
        self.assertFalse(claim_gate.claimable_open(old, new, "prt_other"))
        self.assertFalse(
            claim_gate.claimable_open(dict(old, assignees=["prt_other"]), new, "prt_agent")
        )
        self.assertFalse(
            claim_gate.claimable_open(dict(old, status="active"), new, "prt_agent")
        )

    def test_can_claim_requires_accept_and_write(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, "init", "-q")
            git(root, "config", "user.name", "T")
            git(root, "config", "user.email", "t@example.com")
            (root / ".rtgit").mkdir()
            registry = {
                "protocol": "rtgit/1",
                "participants": [
                    {
                        "participant_id": "prt_agent",
                        "type": "ai",
                        "name": "Agent",
                        "keys": [],
                        "capabilities": ["contract.accept", "code.write"],
                        "trust": "trusted",
                        "status": "active",
                        "confirmed": True,
                        "enrolled_by": "prt_human",
                    }
                ],
            }
            (root / ".rtgit/registry.json").write_text(json.dumps(registry))
            git(root, "add", "-A")
            git(root, "commit", "-q", "-m", "registry")
            contract = {
                "scope": {
                    "claims": [
                        {"mode": "exclusive", "resource": {"type": "file", "path": "x"}}
                    ]
                }
            }
            self.assertTrue(
                claim_gate.can_claim(root, "HEAD", "prt_agent", contract)
            )
            registry["participants"][0]["capabilities"] = ["contract.accept"]
            (root / ".rtgit/registry.json").write_text(json.dumps(registry))
            git(root, "add", "-A")
            git(root, "commit", "-q", "-m", "remove write")
            self.assertFalse(
                claim_gate.can_claim(root, "HEAD", "prt_agent", contract)
            )

    def test_require_test_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            git(root, "init", "-q")
            git(root, "config", "user.name", "T")
            git(root, "config", "user.email", "t@example.com")
            (root / ".rtgit").mkdir()
            config = {
                "protocol": "rtgit/1",
                "repository_id": "repo_01M9AX79EXXGF6SDYYRM604ZAB",
                "project_name": "gate",
                "policy": {"require_test_evidence": True},
            }
            (root / ".rtgit/config.json").write_text(json.dumps(config))
            git(root, "add", "-A")
            git(root, "commit", "-q", "-m", "config")

            commit_only = {
                "status": "completed",
                "completion": {
                    "evidence": [{"kind": "commit", "ref": "a" * 40}]
                },
            }
            error = claim_gate.evidence_policy_error(root, "HEAD", commit_only)
            self.assertIn("passing test/check", error)

            passing = {
                "status": "completed",
                "completion": {
                    "evidence": [
                        {
                            "kind": "check",
                            "name": "unit",
                            "command": "cargo test",
                            "result": "pass",
                            "at": "2026-01-01T00:00:00Z",
                        }
                    ]
                },
            }
            self.assertIsNone(
                claim_gate.evidence_policy_error(root, "HEAD", passing)
            )

            config["policy"]["require_test_evidence"] = False
            (root / ".rtgit/config.json").write_text(json.dumps(config))
            git(root, "add", "-A")
            git(root, "commit", "-q", "-m", "disable")
            self.assertIsNone(
                claim_gate.evidence_policy_error(root, "HEAD", commit_only)
            )


if __name__ == "__main__":
    unittest.main()
