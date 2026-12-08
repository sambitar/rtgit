#!/usr/bin/env python3
"""Add a participant record with confirmed=false for the human to commit.

This is a human-side helper. It never signs or commits; after it runs, the
human reviews the registry, commits with their signing key, and pushes through
the gate. The agent then acknowledges its own enrollment by flipping only its
own `confirmed` to true and committing with its own key.
"""

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
DEFAULT_CAPABILITIES = [
    "code.read",
    "code.write",
    "contract.create",
    "contract.accept",
    "contract.verify",
]


def ulid():
    timestamp = int(time.time() * 1000)
    encoded = "".join(
        CROCKFORD[(timestamp >> (5 * (9 - i))) & 31] for i in range(10)
    )
    randomness = int.from_bytes(os.urandom(10), "big")
    encoded += "".join(
        CROCKFORD[(randomness >> (5 * (15 - i))) & 31] for i in range(16)
    )
    return encoded


def fingerprint(key_path):
    output = subprocess.run(
        ["ssh-keygen", "-lf", str(key_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    if output.returncode != 0:
        sys.exit("could not read the public key: " + output.stderr.strip())
    for token in output.stdout.split():
        if token.startswith("SHA256:") or token.startswith("MD5:"):
            return token
    sys.exit("could not find a key fingerprint")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--path", default=".")
    parser.add_argument("--name", required=True)
    parser.add_argument("--key", required=True, help="OpenSSH public key path")
    parser.add_argument("--type", default="ai", choices=["ai", "automation", "human"])
    parser.add_argument("--participant-id")
    parser.add_argument(
        "--capability",
        action="append",
        dest="capabilities",
        help="repeatable; defaults to code.read, code.write, contract.*",
    )
    args = parser.parse_args()

    root = Path(args.path).resolve()
    registry_path = root / ".rtgit" / "registry.json"
    registry = json.loads(registry_path.read_text(encoding="utf-8"))
    humans = [p for p in registry["participants"] if p.get("type") == "human"]
    if not humans:
        sys.exit("no human participant in the registry to enroll this agent")
    human = humans[0]["participant_id"]

    key_path = Path(os.path.expanduser(args.key))
    public_key = key_path.read_text(encoding="utf-8").strip()
    if not public_key.startswith("ssh-"):
        sys.exit("--key must point to an OpenSSH public key")
    fp = fingerprint(key_path)

    for participant in registry["participants"]:
        for key in participant.get("keys", []):
            if key.get("fingerprint") == fp:
                sys.exit(
                    "this key is already enrolled as "
                    + participant["participant_id"]
                )

    participant_id = args.participant_id or "prt_" + ulid()
    if any(p["participant_id"] == participant_id for p in registry["participants"]):
        sys.exit(participant_id + " is already in the registry")

    registry["participants"].append(
        {
            "participant_id": participant_id,
            "type": args.type,
            "name": args.name,
            "keys": [
                {
                    "algorithm": "ssh",
                    "key": public_key,
                    "fingerprint": fp,
                    "added_by": human,
                }
            ],
            "capabilities": args.capabilities or DEFAULT_CAPABILITIES,
            "trust": "trusted",
            "status": "active",
            "confirmed": False,
            "enrolled_by": human,
        }
    )
    registry_path.write_text(
        json.dumps(registry, indent=2) + "\n", encoding="utf-8"
    )

    print("participant_id=" + participant_id)
    print("fingerprint=" + fp)
    print()
    print("Next (human, signed):")
    print("  git add .rtgit/registry.json")
    print('  git commit -S -m "Enroll ' + args.name + '"')
    print("  git push gate main")
    print()
    print("Then the agent acknowledges its own enrollment with its key, pushes")
    print("the acknowledgment, and the human announces it:")
    print("  rtgit announce enrollment " + participant_id)


if __name__ == "__main__":
    main()
