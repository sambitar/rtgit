"""Tests for the monitor's wake-hook dispatch behavior."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parents[1] / "tools" / "agent-monitor.py"
spec = importlib.util.spec_from_file_location("agent_monitor", MODULE_PATH)
monitor = importlib.util.module_from_spec(spec)
spec.loader.exec_module(monitor)


class MonitorWakeTests(unittest.TestCase):
    def test_filter_matches_kinds(self):
        message = {"kind": "contract.announced"}
        self.assertTrue(monitor.event_matches_filter(message, ""))
        self.assertTrue(
            monitor.event_matches_filter(
                message, "negotiation.message, contract.announced"
            )
        )
        self.assertFalse(
            monitor.event_matches_filter(message, "worker.available")
        )

    def test_dispatch_passes_env_and_stdin(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "out.txt"
            script = (
                "import os, sys\n"
                "open(sys.argv[1], 'w').write("
                "os.environ['RTGIT_EVENT_KIND'] + '|' + "
                "os.environ['RTGIT_CONTRACT_ID'] + '|' + "
                "os.environ['RTGIT_PARTICIPANT_ID'] + '|' + "
                "os.environ['RTGIT_INBOX_PATH'] + '|' + sys.stdin.read())"
            )
            monitor.dispatch_on_event(
                [sys.executable, "-c", script, str(output)],
                {"kind": "contract.announced", "contract_id": "ctr_x"},
                Path(tmp),
                "prt_agent",
                Path(tmp) / "inbox.jsonl",
                5,
            )
            text = output.read_text()
            self.assertTrue(text.startswith("contract.announced|ctr_x|prt_agent|"))
            self.assertIn('"contract_id": "ctr_x"', text)

    def test_timeout_and_failure_do_not_raise(self):
        with tempfile.TemporaryDirectory() as tmp:
            monitor.dispatch_on_event(
                [sys.executable, "-c", "import time; time.sleep(2)"],
                {"kind": "contract.announced"},
                Path(tmp),
                "prt_agent",
                Path(tmp) / "inbox.jsonl",
                0.1,
            )
            monitor.dispatch_on_event(
                [sys.executable, "-c", "raise SystemExit(3)"],
                {"kind": "contract.announced"},
                Path(tmp),
                "prt_agent",
                Path(tmp) / "inbox.jsonl",
                1,
            )


if __name__ == "__main__":
    unittest.main()
