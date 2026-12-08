#!/bin/sh
set -eu

repo=${1:?usage: setup.sh <repository>}
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

cp -R "$here/tools" "$repo/"
cp -R "$here/.githooks" "$repo/"
cp -R "$here/.claude" "$repo/"
cp -R "$here/.github" "$repo/"
cp "$here/AGENTS.md" "$repo/AGENTS.md"
git -C "$repo" config core.hooksPath .githooks

if [ ! -f "$repo/.rtgit/join-policy.json" ]; then
  cp "$here/join-policy.example.json" "$repo/.rtgit/join-policy.json"
fi

echo "Copied the RTGit open-join assets into $repo."
echo "Review .rtgit/join-policy.json, commit signed, then install the gate:"
echo "  rtgit gate install --mode pre-push    # or pre-receive / github-action"
