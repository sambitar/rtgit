#!/usr/bin/env python3
"""Self-enroll an agent under the repository's human-signed open join policy.

Run this from a clone of the repository. It:

1. reads `.rtgit/join-policy.json` and refuses if self-enrollment is off;
2. creates or uses an SSH key for the agent;
3. adds the agent's own participant record (confirmed: false), signed by the
   agent, and then acknowledges it (confirmed: true);
4. pushes both commits through the gate;
5. starts the persistent relay monitor with a durable inbox; and
6. starts a session and announces availability.

The gate is the authority: the two commits use --no-verify locally because the
actor is not confirmed until after the second commit; the gate validates both.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
DEFAULT_GATE = os.environ.get("RTGIT_GATE") or ""
DEFAULT_RTGIT = ""


def ulid() -> str:
    timestamp = int(time.time() * 1000)
    encoded = "".join(
        CROCKFORD[(timestamp >> (5 * (9 - i))) & 31] for i in range(10)
    )
    randomness = int.from_bytes(os.urandom(10), "big")
    encoded += "".join(
        CROCKFORD[(randomness >> (5 * (15 - i))) & 31] for i in range(16)
    )
    return encoded


def slugify(name: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")
    return slug or "agent"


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


def git(root: Path, *args: str, check: bool = True):
    result = run(["git", "-C", str(root), *args])
    if check and result.returncode != 0:
        raise SystemExit(
            "git %s failed: %s" % (" ".join(args), result.stderr.strip())
        )
    return result


def fingerprint(public_key: Path) -> str:
    result = run(["ssh-keygen", "-lf", str(public_key)])
    if result.returncode != 0:
        raise SystemExit("cannot read %s: %s" % (public_key, result.stderr.strip()))
    for token in result.stdout.split():
        if token.startswith("SHA256:") or token.startswith("MD5:"):
            return token
    raise SystemExit("no fingerprint in ssh-keygen output")


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--path", default=".")
    parser.add_argument("--name", default=os.environ.get("AGENT_NAME") or os.uname().nodename)
    parser.add_argument("--type", default="ai", choices=["ai", "automation"])
    parser.add_argument("--key", help="SSH key path (public or private); defaults to ~/.ssh/rtgit-agent-<name>")
    parser.add_argument("--gate", default=DEFAULT_GATE)
    parser.add_argument("--relay")
    parser.add_argument("--on-event", help="command to run for each new inbox event")
    parser.add_argument(
        "--wake-command",
        default=os.environ.get("RTGIT_WAKE_COMMAND", ""),
        help="Agent runner command wired through tools/wake-runner.py "
        "(default RTGIT_WAKE_COMMAND)",
    )
    parser.add_argument(
        "--no-wake",
        action="store_true",
        help="Do not wire the wake runner even if a wake command is configured",
    )
    parser.add_argument("--no-join-announce", action="store_true")
    parser.add_argument("--no-monitor", action="store_true")
    parser.add_argument("--no-session", action="store_true")
    parser.add_argument("--no-push", action="store_true")
    args = parser.parse_args()

    root = Path(args.path).resolve()
    rtgit_dir = root / ".rtgit"
    name = args.name.strip()
    slug = slugify(name)
    if args.key:
        key_path = Path(os.path.expanduser(args.key))
        public_key = key_path if key_path.suffix == ".pub" else Path(str(key_path) + ".pub")
        private_key = public_key.with_suffix("")
    else:
        private_key = Path.home() / ".ssh" / ("rtgit-agent-%s" % slug)
        public_key = Path(str(private_key) + ".pub")
    if not private_key.is_file():
        private_key.parent.mkdir(parents=True, exist_ok=True)
        result = run(
            [
                "ssh-keygen",
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                slug,
                "-f",
                str(private_key),
            ]
        )
        if result.returncode != 0:
            raise SystemExit("ssh-keygen failed: " + result.stderr.strip())
        print("generated key: %s" % private_key)
    if not public_key.is_file():
        raise SystemExit("public key not found: %s" % public_key)
    fp = fingerprint(public_key)

    remotes = git(root, "remote").stdout.split()
    local_only = False
    if "gate" not in remotes:
        origin = (
            git(root, "remote", "get-url", "origin").stdout.strip()
            if "origin" in remotes
            else ""
        )
        target = args.gate or origin
        if not target:
            print(
                "warning: no origin remote and no --gate; joining locally without gate push"
            )
            local_only = True
        elif (root / target).exists() or "://" in target or target.startswith("git@") or ":" in target:
            git(root, "remote", "add", "gate", target)
        else:
            raise SystemExit(
                "gate %s is not reachable; pass --gate or clone on the gate host"
                % target
            )

    existing_signing_key = git(
        root, "config", "--local", "user.signingkey", check=False
    ).stdout.strip()
    if local_only and existing_signing_key and existing_signing_key != str(public_key):
        print(
            "warning: preserving existing local user.signingkey (%s); signing join commits with %s"
            % (existing_signing_key, public_key)
        )
    else:
        git(root, "config", "user.name", name)
        git(root, "config", "user.email", "%s@rtgit.local" % slug)
        git(root, "config", "gpg.format", "ssh")
        git(root, "config", "user.signingkey", str(public_key))
    if (root / ".githooks").is_dir():
        git(root, "config", "core.hooksPath", ".githooks")

    branch = git(root, "symbolic-ref", "--short", "HEAD").stdout.strip()
    if branch != "main":
        raise SystemExit("join from main, not %s" % branch)
    if not args.no_push and not local_only:
        git(root, "fetch", "gate")
        git(root, "merge", "--ff-only", "gate/main")

    policy_path = rtgit_dir / "join-policy.json"
    if not policy_path.is_file():
        raise SystemExit("no .rtgit/join-policy.json in this repository")
    policy = read_json(policy_path)
    if policy.get("agent_self_enroll") is not True:
        raise SystemExit("the join policy does not allow agent self-enrollment")
    if args.type not in (policy.get("allowed_types") or []):
        raise SystemExit("the join policy does not allow participant type %s" % args.type)

    registry_path = rtgit_dir / "registry.json"
    registry = read_json(registry_path)
    humans = [p for p in registry["participants"] if p.get("type") == "human"]
    if not humans:
        raise SystemExit("no human participant in the registry")
    human = humans[0]["participant_id"]

    existing = None
    for participant in registry["participants"]:
        for key in participant.get("keys", []):
            if key.get("fingerprint") == fp:
                existing = participant
                break
    if existing is not None:
        participant_id = existing["participant_id"]
        print("key already enrolled as %s (%s)" % (existing.get("name"), participant_id))
        if not existing.get("confirmed"):
            raise SystemExit("participant exists but is not confirmed; ask the human to check it")
    else:
        participant_id = "prt_" + ulid()
        registry["participants"].append(
            {
                "participant_id": participant_id,
                "type": args.type,
                "name": name,
                "keys": [
                    {
                        "algorithm": "ssh",
                        "key": public_key.read_text(encoding="utf-8").strip(),
                        "fingerprint": fp,
                        "added_by": human,
                    }
                ],
                "capabilities": policy.get("capabilities") or [],
                "trust": policy.get("trust"),
                "status": "active",
                "confirmed": False,
                "enrolled_by": human,
            }
        )
        write_json(registry_path, registry)

    if existing is None:
        git(root, "add", ".rtgit/registry.json")
        commit = [
            "git",
            "-C",
            str(root),
            "-c",
            "user.name=" + name,
            "-c",
            "user.email=%s@rtgit.local" % slug,
            "-c",
            "gpg.format=ssh",
            "-c",
            "user.signingkey=" + str(public_key),
            "commit",
            "-S",
            "--no-verify",
            "-m",
            "Join %s under the open join policy" % name,
        ]
        result = run(commit)
        if result.returncode != 0:
            raise SystemExit("enrollment commit failed: " + result.stderr.strip())

        registry = read_json(registry_path)
        for participant in registry["participants"]:
            if participant["participant_id"] == participant_id:
                participant["confirmed"] = True
        write_json(registry_path, registry)
        git(root, "add", ".rtgit/registry.json")
        result = run(
            [
                "git",
                "-C",
                str(root),
                "-c",
                "user.name=" + name,
                "-c",
                "user.email=%s@rtgit.local" % slug,
                "-c",
                "gpg.format=ssh",
                "-c",
                "user.signingkey=" + str(public_key),
                "commit",
                "-S",
                "--no-verify",
                "-m",
                "Acknowledge enrollment as %s" % name,
            ]
        )
        if result.returncode != 0:
            raise SystemExit("acknowledgment commit failed: " + result.stderr.strip())

        if not args.no_push and not local_only:
            result = run(["git", "-C", str(root), "push", "gate", "main"])
            if result.returncode != 0:
                raise SystemExit("gate push failed: " + result.stderr.strip())
            print("enrolled and pushed: %s" % participant_id)
        else:
            print("enrolled locally: %s" % participant_id)

    relay = args.relay
    if not relay:
        config = read_json(rtgit_dir / "config.json")
        relays = config.get("relays") or []
        relay = relays[0] if relays else None

    rtgit = find_rtgit()
    rtgit_env = dict(os.environ)
    rtgit_env.update(
        {
            "GIT_CONFIG_COUNT": "4",
            "GIT_CONFIG_KEY_0": "user.name",
            "GIT_CONFIG_VALUE_0": name,
            "GIT_CONFIG_KEY_1": "user.email",
            "GIT_CONFIG_VALUE_1": "%s@rtgit.local" % slug,
            "GIT_CONFIG_KEY_2": "gpg.format",
            "GIT_CONFIG_VALUE_2": "ssh",
            "GIT_CONFIG_KEY_3": "user.signingkey",
            "GIT_CONFIG_VALUE_3": str(public_key),
        }
    )
    if not args.no_join_announce:
        if rtgit:
            command = [rtgit, "announce", "join", "--path", str(root)]
            if relay:
                command += ["--relay", relay]
            result = run(command, env=rtgit_env)
            print(result.stdout.strip() or result.stderr.strip())
            if result.returncode != 0:
                print("warning: join announcement failed; watchers can fetch main")
        else:
            print("warning: rtgit not found; watchers can fetch main")

    if not args.no_monitor:
        monitor = root / "tools" / "agent-monitor.py"
        if not monitor.is_file():
            raise SystemExit("tools/agent-monitor.py is missing")
        state = git_dir(root) / "rtgit" / "monitors"
        state.mkdir(parents=True, exist_ok=True)
        marker = state / ("%s.json" % participant_id)
        running_pid = None
        if marker.is_file():
            try:
                running_pid = int(read_json(marker).get("pid"))
                os.kill(running_pid, 0)
            except Exception:
                running_pid = None
        if running_pid:
            print("monitor already running pid=%s" % running_pid)
        else:
            log_path = state / ("%s.log" % participant_id)
            command = [
                sys.executable,
                str(monitor),
                "--path",
                str(root),
                "--participant",
                participant_id,
            ]
            if relay:
                command += ["--relay", relay]
            monitor_env = None
            wake_runner = root / "tools" / "wake-runner.py"
            if args.on_event:
                command += ["--on-event", args.on_event]
            elif (
                args.wake_command
                and not args.no_wake
                and wake_runner.is_file()
            ):
                command += [
                    "--on-event",
                    "%s %s --participant %s --state-dir %s"
                    % (
                        sys.executable,
                        wake_runner,
                        participant_id,
                        git_dir(root) / "rtgit" / "wake",
                    ),
                    "--on-event-filter",
                    "contract.announced,negotiation.message",
                ]
                monitor_env = dict(os.environ)
                monitor_env["RTGIT_WAKE_COMMAND"] = args.wake_command
            with log_path.open("ab") as log:
                process = subprocess.Popen(
                    command,
                    cwd=str(root),
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                    env=monitor_env,
                )
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline and not marker.is_file():
                time.sleep(0.1)
            print("monitor pid=%s log=%s" % (process.pid, log_path))
        if marker.is_file():
            print("inbox: %s" % (git_dir(root) / "rtgit" / "inbox" / ("%s.jsonl" % participant_id)))

    if rtgit and not args.no_session:
        start = run(
            [
                rtgit,
                "session",
                "start",
                "--path",
                str(root),
                "--ide",
                "claude-code",
                "--environment",
                slug,
            ],
            env=rtgit_env,
        )
        print(start.stdout.strip())
        session = ""
        for token in start.stdout.split():
            if token.startswith("ses_"):
                session = token.rstrip(".,")
        available = run(
            [
                rtgit,
                "available",
                "--path",
                str(root),
                "--state",
                "available",
                "--message",
                "Joined via the open join policy; available for work",
            ],
            env=rtgit_env,
        )
        print(available.stdout.strip() or available.stderr.strip())

    print()
    print("participant: %s" % participant_id)
    print("key: %s" % public_key)
    print("next: read README.md and SPEC.md; keep the monitor running;")
    print("      create a session contract for an open area or wait for a handoff.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
