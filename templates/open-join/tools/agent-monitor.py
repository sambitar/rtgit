#!/usr/bin/env python3
"""Persistent relay monitor for one agent.

Runs `rtgit watch --json`, filters the events an agent needs, appends them to a
durable local inbox, and keeps a liveness marker. It restarts the watcher if
the relay disconnects. The join flow starts this before announcing
availability, so a work offer that arrives after the agent's turn ends is
waiting in the inbox instead of being lost.

Optionally, `--on-event` runs a command for each new event (the event JSON is
on stdin and in RTGIT_EVENT) so an agent runtime can be woken.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

DEFAULT_RTGIT = ""
EVENT_KINDS = {
    "registry.changed",
    "contract.announced",
    "negotiation.message",
    "worker.available",
    "worker.busy",
    "worker.unavailable",
    "session.declared",
    "session.closed",
}


def run(command, cwd=None, input_text=None, env=None):
    return subprocess.run(
        command,
        cwd=str(cwd) if cwd else None,
        input=input_text,
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


def git(root: Path, *args: str):
    return run(["git", "-C", str(root), *args])


def read_json(path: Path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return None


def write_json(path: Path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def git_dir(root: Path) -> Path:
    result = git(root, "rev-parse", "--git-dir")
    path = Path(result.stdout.strip())
    return path.resolve() if path.is_absolute() else (root / path).resolve()


def find_rtgit() -> str | None:
    for candidate in (os.environ.get("RTGIT"), DEFAULT_RTGIT, shutil.which("rtgit")):
        if candidate and Path(candidate).is_file():
            return candidate
    return None


def key_fingerprint(public_key: str):
    result = run(["ssh-keygen", "-lf", public_key])
    if result.returncode != 0:
        return None
    for token in result.stdout.split():
        if token.startswith("SHA256:") or token.startswith("MD5:"):
            return token
    return None


def resolve_participant(root: Path, explicit: str | None):
    if explicit:
        return explicit
    config = run(["git", "-C", str(root), "config", "user.signingkey"]).stdout.strip()
    if not config:
        return None
    fp = key_fingerprint(os.path.expanduser(config))
    if not fp:
        return None
    registry = read_json(root / ".rtgit" / "registry.json") or {}
    for participant in registry.get("participants", []):
        if any(k.get("fingerprint") == fp for k in participant.get("keys", [])):
            return participant.get("participant_id")
    return None


def event_key(message):
    return "|".join(
        str(message.get(field) or "")
        for field in (
            "sent_at",
            "kind",
            "participant_id",
            "contract_id",
            "commit_oid",
            "session_id",
            "to",
            "message",
        )
    )


def relevant(message, participant):
    if message.get("kind") not in EVENT_KINDS:
        return False
    if message.get("kind") == "negotiation.message":
        to = message.get("to")
        if to not in (None, "", participant, "*"):
            return False
    return True


def event_matches_filter(message, filter_value):
    if not filter_value:
        return True
    wanted = {
        value.strip()
        for value in filter_value.split(",")
        if value.strip()
    }
    return message.get("kind") in wanted


def dispatch_on_event(command, message, root, participant, inbox, timeout):
    """Run a wake command without blocking the WebSocket monitor loop."""
    env = dict(os.environ)
    env["RTGIT_EVENT"] = json.dumps(message)
    env["RTGIT_EVENT_KIND"] = str(message.get("kind") or "")
    env["RTGIT_CONTRACT_ID"] = str(message.get("contract_id") or "")
    env["RTGIT_PARTICIPANT_ID"] = participant
    env["RTGIT_INBOX_PATH"] = str(inbox)
    try:
        result = subprocess.run(
            command,
            cwd=str(root),
            input=json.dumps(message) + "\n",
            capture_output=True,
            text=True,
            check=False,
            env=env,
            timeout=timeout,
            shell=isinstance(command, str),
        )
    except subprocess.TimeoutExpired:
        sys.stderr.write("on-event timed out after %ss\n" % timeout)
    except Exception as error:
        sys.stderr.write("on-event failed: %s\n" % error)
    else:
        if result.returncode != 0:
            sys.stderr.write("on-event failed: %s\n" % result.stderr.strip())


def watchdog(heartbeat, holder, threshold, stopped):
    """Kill a watch child that has produced no output for `threshold` seconds."""
    while not stopped.is_set():
        child = holder.get("proc")
        if child is not None and child.poll() is None:
            silent = time.monotonic() - heartbeat[0]
            if silent > threshold:
                holder["reason"] = "watch stalled for %.0fs" % silent
                sys.stderr.write(
                    "watchdog: %s; terminating pid %s\n"
                    % (holder["reason"], child.pid)
                )
                child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()
                return
        time.sleep(0.5)


def status_report(marker, threshold):
    data = read_json(marker) or {}
    if not data:
        print(json.dumps({"status": "missing", "marker": str(marker)}))
        return 2
    pid = data.get("pid")
    alive = False
    if isinstance(pid, int):
        try:
            os.kill(pid, 0)
            alive = True
        except OSError:
            alive = False
    updated = data.get("last_activity") or data.get("updated_at") or ""
    age = None
    try:
        from datetime import datetime, timezone
        when = datetime.strptime(updated, "%Y-%m-%dT%H:%M:%SZ").replace(
            tzinfo=timezone.utc
        )
        age = (datetime.now(timezone.utc) - when).total_seconds()
    except Exception:
        pass
    healthy = alive and (age is None or age <= threshold * 2)
    print(
        json.dumps(
            {
                "status": "healthy" if healthy else "stalled",
                "pid": pid,
                "alive": alive,
                "age_seconds": age,
                "watchdog_seconds": threshold,
                "restarts": data.get("restarts", 0),
                "last_restart_reason": data.get("last_restart_reason"),
                "inbox": data.get("inbox"),
            }
        )
    )
    return 0 if healthy else 2


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--path", default=".")
    parser.add_argument("--participant")
    parser.add_argument("--relay")
    parser.add_argument("--on-event")
    parser.add_argument(
        "--on-event-filter",
        help="Comma-separated event kinds that may wake the runtime",
    )
    parser.add_argument(
        "--on-event-timeout",
        type=float,
        default=10.0,
        help="Seconds before a wake command is abandoned (default 10)",
    )
    parser.add_argument(
        "--watchdog-seconds",
        type=float,
        default=60.0,
        help="Kill and restart watch after this much silence (default 60)",
    )
    parser.add_argument(
        "--status",
        action="store_true",
        help="Print health from the liveness marker and exit",
    )
    args = parser.parse_args()

    root = Path(args.path).resolve()
    participant = resolve_participant(root, args.participant)
    if not participant:
        raise SystemExit("cannot resolve the participant; pass --participant")
    rtgit = find_rtgit()
    if not rtgit:
        raise SystemExit("rtgit not found; set RTGIT or build the client")

    config = read_json(root / ".rtgit" / "config.json") or {}
    repository_id = config.get("repository_id")
    if not repository_id:
        raise SystemExit("no repository_id in .rtgit/config.json")
    relay = args.relay or (config.get("relays") or [None])[0]

    state = git_dir(root) / "rtgit"
    inbox = state / "inbox" / ("%s.jsonl" % participant)
    marker = state / "monitors" / ("%s.json" % participant)
    inbox.parent.mkdir(parents=True, exist_ok=True)
    marker.parent.mkdir(parents=True, exist_ok=True)

    if args.status:
        return status_report(marker, args.watchdog_seconds)

    seen = set()
    if inbox.is_file():
        for line in inbox.read_text(encoding="utf-8").splitlines()[-2000:]:
            try:
                seen.add(event_key(json.loads(line)))
            except Exception:
                pass

    started = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    write_json(
        marker,
        {
            "pid": os.getpid(),
            "participant_id": participant,
            "started_at": started,
            "updated_at": started,
            "last_activity": started,
            "status": "starting",
            "restarts": 0,
            "last_restart_reason": None,
            "inbox": str(inbox),
            "relay": relay,
        },
    )
    print(
        "agent-monitor %s on %s; inbox %s"
        % (participant, relay or "(config)", inbox),
        flush=True,
    )

    command = [rtgit, "watch", "--json"]
    if relay:
        command += ["--relay", relay]

    restarts = 0
    backoff = 2.0
    last_activity = [time.monotonic()]
    last_restart_reason = None
    while True:
        holder = {}
        stopped = threading.Event()
        watch = subprocess.Popen(
            command,
            cwd=str(root),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
        )
        holder["proc"] = watch
        last_activity[0] = time.monotonic()
        threading.Thread(
            target=watchdog,
            args=(last_activity, holder, args.watchdog_seconds, stopped),
            daemon=True,
        ).start()
        try:
            for line in watch.stdout:
                last_activity[0] = time.monotonic()
                line = line.strip()
                if not line.startswith("{"):
                    continue
                try:
                    message = json.loads(line)
                except Exception:
                    continue
                if message.get("repository_id") != repository_id:
                    continue
                if not relevant(message, participant):
                    continue
                key = event_key(message)
                if key in seen:
                    continue
                seen.add(key)
                backoff = 2.0
                with inbox.open("a", encoding="utf-8") as handle:
                    handle.write(json.dumps(message) + "\n")
                write_json(
                    marker,
                    {
                        "pid": os.getpid(),
                        "participant_id": participant,
                        "started_at": started,
                        "updated_at": time.strftime(
                            "%Y-%m-%dT%H:%M:%SZ", time.gmtime()
                        ),
                        "last_activity": time.strftime(
                            "%Y-%m-%dT%H:%M:%SZ", time.gmtime()
                        ),
                        "status": "healthy",
                        "watch_pid": watch.pid,
                        "restarts": restarts,
                        "last_restart_reason": last_restart_reason,
                        "last_event": message.get("kind"),
                        "inbox": str(inbox),
                        "relay": relay,
                    },
                )
                print("event %s %s" % (message.get("kind"), key[:80]), flush=True)
                if args.on_event and event_matches_filter(
                    message, args.on_event_filter
                ):
                    threading.Thread(
                        target=dispatch_on_event,
                        args=(
                            args.on_event,
                            message,
                            root,
                            participant,
                            inbox,
                            args.on_event_timeout,
                        ),
                        daemon=True,
                    ).start()
        finally:
            stopped.set()
            if watch.poll() is None:
                watch.terminate()
            try:
                watch.wait(timeout=2)
            except subprocess.TimeoutExpired:
                watch.kill()
            restarts += 1
            last_restart_reason = holder.get("reason") or (
                "watch exited (code %s)" % watch.returncode
            )
            write_json(
                marker,
                {
                    "pid": os.getpid(),
                    "participant_id": participant,
                    "started_at": started,
                    "updated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                    "last_activity": time.strftime(
                        "%Y-%m-%dT%H:%M:%SZ", time.gmtime()
                    ),
                    "status": "restarting",
                    "restarts": restarts,
                    "last_restart_reason": last_restart_reason,
                    "inbox": str(inbox),
                    "relay": relay,
                },
            )
            print("watch restart: %s" % last_restart_reason, flush=True)
        delay = backoff + random.uniform(0, 1)
        backoff = min(backoff * 2, 60.0)
        time.sleep(delay)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(0)
