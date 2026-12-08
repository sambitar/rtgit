#!/usr/bin/env python3
"""Restart an existing agent monitor with the wake runner wired in.

Existing monitors were often started before `--on-event` existed. This helper
stops the old monitor process group and starts a fresh monitor with the wake
runner when RTGIT_WAKE_COMMAND (or --wake-command) is configured.
"""

from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path


def git_dir(root: Path) -> Path:
    result = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "--git-dir"],
        capture_output=True,
        text=True,
        check=False,
    )
    path = Path(result.stdout.strip())
    return path.resolve() if path.is_absolute() else (root / path).resolve()


def read_json(path: Path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--path", default=".")
    parser.add_argument("--participant", required=True)
    parser.add_argument("--relay")
    parser.add_argument(
        "--wake-command", default=os.environ.get("RTGIT_WAKE_COMMAND", "")
    )
    parser.add_argument("--no-wake", action="store_true")
    parser.add_argument("--watchdog-seconds", type=float, default=60.0)
    args = parser.parse_args()

    root = Path(args.path).resolve()
    state = git_dir(root) / "rtgit"
    marker = state / "monitors" / ("%s.json" % args.participant)
    old = read_json(marker) or {}
    old_pid = old.get("pid")
    if isinstance(old_pid, int):
        try:
            os.killpg(os.getpgid(old_pid), signal.SIGTERM)
            print("stopped monitor process group %s" % old_pid)
            time.sleep(1)
        except OSError:
            pass

    config = read_json(root / ".rtgit" / "config.json") or {}
    relay = args.relay or (config.get("relays") or [None])[0]
    command = [
        sys.executable,
        str(root / "tools" / "agent-monitor.py"),
        "--path",
        str(root),
        "--participant",
        args.participant,
        "--watchdog-seconds",
        str(args.watchdog_seconds),
    ]
    if relay:
        command += ["--relay", relay]
    env = None
    if args.wake_command and not args.no_wake:
        command += [
            "--on-event",
            "%s %s --participant %s --state-dir %s"
            % (
                sys.executable,
                root / "tools" / "wake-runner.py",
                args.participant,
                state / "wake",
            ),
            "--on-event-filter",
            "contract.announced,negotiation.message",
        ]
        env = dict(os.environ)
        env["RTGIT_WAKE_COMMAND"] = args.wake_command

    log_path = state / "monitors" / ("%s.log" % args.participant)
    with log_path.open("ab") as log:
        process = subprocess.Popen(
            command,
            cwd=str(root),
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
            env=env,
        )
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        current = read_json(marker) or {}
        if current.get("pid") == process.pid:
            break
        time.sleep(0.1)
    print("monitor pid=%s log=%s wake=%s" % (
        process.pid,
        log_path,
        "on" if env else "off",
    ))
    return 0


if __name__ == "__main__":
    sys.exit(main())
