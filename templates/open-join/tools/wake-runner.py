#!/usr/bin/env python3
"""Debounced wake runner for agent-monitor `--on-event`.

Reads one relay event, decides whether it is actionable, suppresses duplicate
bursts with a per-event cooldown, then invokes a configured agent runner.

Runner command may be a shell command (placeholders: {event_kind},
{contract_id}, {participant_id}, {inbox}) or an http(s) webhook URL, which
receives the event JSON as a POST body.
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import json
import os
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ACTIONABLE = {
    "contract.announced",
    "negotiation.message",
    "contract.closeout",
}
CLOSED_STATUSES = {"completed", "verified", "rejected", "cancelled", "abandoned", "superseded"}


def log(path: Path, record: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(record, sort_keys=True) + "\n")


def actionable(event: dict, participant: str | None) -> bool:
    kind = event.get("kind")
    if kind not in ACTIONABLE:
        return False
    if kind == "contract.announced":
        return event.get("contract_status") not in CLOSED_STATUSES
    if kind == "negotiation.message":
        to = event.get("to")
        if to not in (None, "", "*", participant):
            return False
    return True


def cooldown_key(event: dict) -> str:
    contract = event.get("contract_id") or event.get("thread_id") or "none"
    return "%s:%s" % (event.get("kind"), contract)


@contextlib.contextmanager
def locked(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+", encoding="utf-8") as handle:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def should_wake(state_path: Path, key: str, cooldown: float) -> bool:
    now = time.time()
    state = {}
    try:
        state = json.loads(state_path.read_text(encoding="utf-8"))
    except Exception:
        state = {}
    if now - float(state.get(key, 0)) < cooldown:
        return False
    state[key] = now
    state_path.write_text(json.dumps(state), encoding="utf-8")
    return True


def run_runner(command: str, event: dict, participant: str, inbox: str, timeout: float) -> int:
    text = json.dumps(event)
    values = {
        "event_kind": str(event.get("kind") or ""),
        "contract_id": str(event.get("contract_id") or event.get("thread_id") or ""),
        "participant_id": participant,
        "inbox": inbox,
    }
    if command.startswith("http://") or command.startswith("https://"):
        request = urllib.request.Request(
            command,
            data=text.encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return 0 if 200 <= response.status < 300 else 1
    rendered = command.format(**values)
    env = dict(os.environ)
    env["RTGIT_EVENT"] = text
    env["RTGIT_EVENT_KIND"] = values["event_kind"]
    env["RTGIT_CONTRACT_ID"] = values["contract_id"]
    env["RTGIT_PARTICIPANT_ID"] = participant
    env["RTGIT_INBOX_PATH"] = inbox
    result = subprocess.run(
        rendered,
        shell=True,
        input=text + "\n",
        text=True,
        capture_output=True,
        env=env,
        timeout=timeout,
    )
    return result.returncode


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--command",
        default=os.environ.get("RTGIT_WAKE_COMMAND", ""),
        help="Runner shell command or webhook URL (default RTGIT_WAKE_COMMAND)",
    )
    parser.add_argument("--cooldown", type=float, default=10.0)
    parser.add_argument("--timeout", type=float, default=60.0)
    parser.add_argument("--participant", default=os.environ.get("RTGIT_PARTICIPANT_ID", ""))
    parser.add_argument("--inbox", default=os.environ.get("RTGIT_INBOX_PATH", ""))
    parser.add_argument("--state-dir", default=".git/rtgit/wake")
    args = parser.parse_args()

    raw = sys.stdin.read().strip() or os.environ.get("RTGIT_EVENT", "")
    if not raw:
        print("wake-runner: no event on stdin", file=sys.stderr)
        return 2
    try:
        event = json.loads(raw)
    except Exception as error:
        print("wake-runner: invalid event JSON: %s" % error, file=sys.stderr)
        return 2

    state_dir = Path(args.state_dir)
    log_path = state_dir / "wake.log"
    participant = args.participant or str(event.get("to") or "")
    if not actionable(event, participant):
        log(log_path, {"action": "skip", "reason": "not actionable", "event": event})
        return 0

    key = cooldown_key(event)
    state_path = state_dir / "cooldown.json"
    with locked(state_dir / "wake.lock"):
        if not should_wake(state_path, key, args.cooldown):
            log(
                log_path,
                {"action": "skip", "reason": "cooldown", "key": key, "event": event},
            )
            return 0

    command = os.environ.get("RTGIT_WAKE_COMMAND", args.command)
    if not command:
        log(log_path, {"action": "skip", "reason": "no runner command", "key": key})
        return 0

    started = time.time()
    try:
        code = run_runner(command, event, participant, args.inbox, args.timeout)
    except subprocess.TimeoutExpired:
        log(log_path, {"action": "error", "reason": "timeout", "key": key})
        return 1
    except Exception as error:
        log(log_path, {"action": "error", "reason": str(error), "key": key})
        return 1
    log(
        log_path,
        {
            "action": "wake",
            "key": key,
            "exit_code": code,
            "duration_ms": int((time.time() - started) * 1000),
            "event": event,
        },
    )
    return code


if __name__ == "__main__":
    sys.exit(main())
