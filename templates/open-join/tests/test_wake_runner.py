"""Tests for the debounced wake runner."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1] / "tools"
RUNNER = TOOLS / "wake-runner.py"


class WakeRunnerTests(unittest.TestCase):
    def run_runner(self, event, state, command, cooldown="10"):
        return subprocess.run(
            [
                sys.executable,
                str(RUNNER),
                "--participant",
                "prt_agent",
                "--state-dir",
                str(state),
                "--command",
                command,
                "--cooldown",
                cooldown,
            ],
            input=json.dumps(event) + "\n",
            text=True,
            capture_output=True,
        )

    def test_actionable_event_wakes_once_then_cooldown(self):
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / "wake"
            marker = Path(tmp) / "woke.txt"
            command = "%s -c \"open(%r, 'a').write('woke\\n')\"" % (
                sys.executable,
                str(marker),
            )
            event = {
                "kind": "contract.announced",
                "contract_id": "ctr_one",
                "contract_status": "proposed",
            }
            first = self.run_runner(event, state, command)
            self.assertEqual(first.returncode, 0, first.stderr)
            self.assertEqual(marker.read_text().count("woke"), 1)
            second = self.run_runner(event, state, command)
            self.assertEqual(second.returncode, 0)
            self.assertEqual(marker.read_text().count("woke"), 1)
            log = (state / "wake.log").read_text()
            self.assertIn('"reason": "cooldown"', log)

    def test_non_actionable_and_runner_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp) / "wake"
            skipped = self.run_runner(
                {"kind": "worker.available"}, state, "true"
            )
            self.assertEqual(skipped.returncode, 0)
            failed = self.run_runner(
                {
                    "kind": "negotiation.message",
                    "contract_id": "ctr_two",
                    "to": "prt_agent",
                },
                state,
                "exit 7",
            )
            self.assertEqual(failed.returncode, 7)
            log = (state / "wake.log").read_text()
            self.assertIn('"exit_code": 7', log)


if __name__ == "__main__":
    unittest.main()
