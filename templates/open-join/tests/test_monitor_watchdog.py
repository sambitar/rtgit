"""Tests for the monitor's stalled-watch recovery."""

from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1] / "tools"


class MonitorWatchdogTest(unittest.TestCase):
    def test_stalled_watch_is_killed_and_restarted(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            repo.mkdir()
            subprocess.run(["git", "-C", str(repo), "init", "-q"], check=True)
            (repo / ".rtgit").mkdir()
            (repo / ".rtgit/config.json").write_text(
                json.dumps(
                    {
                        "protocol": "rtgit/1",
                        "repository_id": "repo_01M9AX79EXXGF6SDYYRM604ZAB",
                        "project_name": "watchdog",
                        "relays": [],
                    }
                )
            )
            starts = root / "starts.log"
            fake = root / "fake-rtgit"
            fake.write_text(
                "#!/usr/bin/env python3\n"
                "import sys, time\n"
                "open(%r, 'a').write('start\\n')\n"
                "time.sleep(30)\n" % str(starts)
            )
            fake.chmod(0o755)

            env = dict(os.environ)
            env["RTGIT"] = str(fake)
            monitor = subprocess.Popen(
                [
                    sys.executable,
                    str(TOOLS / "agent-monitor.py"),
                    "--path",
                    str(repo),
                    "--participant",
                    "prt_watchdog",
                    "--watchdog-seconds",
                    "0.5",
                ],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                start_new_session=True,
            )
            try:
                deadline = 8.0
                marker = repo / ".git/rtgit/monitors/prt_watchdog.json"
                found = None
                import time

                end = time.monotonic() + deadline
                while time.monotonic() < end:
                    if marker.is_file():
                        data = json.loads(marker.read_text())
                        if data.get("restarts", 0) >= 1:
                            found = data
                            break
                    time.sleep(0.1)
                self.assertIsNotNone(found, "monitor never reported a restart")
                self.assertIn(
                    "stalled",
                    (found.get("last_restart_reason") or "").lower(),
                    found,
                )
                end = time.monotonic() + 8
                while time.monotonic() < end:
                    if len(starts.read_text().splitlines()) >= 2:
                        break
                    time.sleep(0.1)
                self.assertGreaterEqual(
                    len(starts.read_text().splitlines()), 2
                )
            finally:
                try:
                    os.killpg(os.getpgid(monitor.pid), signal.SIGTERM)
                except OSError:
                    pass
                monitor.wait(timeout=5)
                if monitor.stdout:
                    monitor.stdout.close()


if __name__ == "__main__":
    unittest.main()
