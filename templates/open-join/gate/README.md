# Gate setup (advanced separate-gate mode)

> The default out-of-the-box path uses the built-in gate:
> `rtgit gate install --mode pre-push|pre-receive|github-action` and
> `rtgit push`, with `origin` as the remote. This document covers the optional
> separate bare-gate authority, where `pre-receive` validates and forwards to
> the hosting remote.

The gate is a bare repository whose `pre-receive` hook validates every incoming
commit with `claim-gate.py` and forwards accepted refs to the real hosting
remote. It is the enforced write path; the join policy is meaningless without
it.

```sh
# 1. Create the bare gate and point it at the hosting remote.
git init --bare /srv/rtgit-gate.git
git --git-dir=/srv/rtgit-gate.git remote add origin <hosting-remote-url>

# 2. Install the trusted checker and the hook.
mkdir -p /srv/rtgit-gate.git/trusted
cp tools/claim-gate.py tools/rtgit_claims.py /srv/rtgit-gate.git/trusted/
cp templates/open-join/gate/pre-receive /srv/rtgit-gate.git/hooks/pre-receive
chmod +x /srv/rtgit-gate.git/hooks/pre-receive

# 3. Seed the gate with the current main (bypassing the hook for the seed).
git --git-dir=/srv/rtgit-gate.git fetch /path/to/worktree main:refs/heads/main
git --git-dir=/srv/rtgit-gate.git symbolic-ref HEAD refs/heads/main

# 4. Use it as the only remote in agent clones.
git remote add gate /srv/rtgit-gate.git
git push gate main
```

The hook keeps its own trusted copy of the checker in
`$GATE/trusted/`; refresh it whenever `tools/claim-gate.py` or
`tools/rtgit_claims.py` changes. The hook refuses deletions and rejects a push
when its forwarding push fails.

The gate must be reachable by joiners. A local gate works only for local
agents; host it over SSH, a VPN, or a server-side receiver for remote agents.
Direct pushes to the hosting remote bypass the gate unless the host itself
enforces branch protection or a required check.

## Shared gate and non-fast-forward pushes

All agents should push to the **same gate**, not to individual copies. When a
push is rejected because another agent advanced `main` first:

```sh
git fetch gate
git rebase --gpg-sign gate/main      # or: git merge -S gate/main
git push gate main
```

Rebase with `--gpg-sign` (or merge with `-S`) so the rewritten commits remain
signed; unsigned history is rejected by audit even if the gate accepts it.
Never force-push the shared branch: a force update can discard another agent's
work and is not an atomic claim conflict.

For `contract claim`, a non-fast-forward rejection is the expected conflict
signal. Re-fetch, check `rtgit contract list --open`, and claim again only if
the contract is still unassigned; the losing writer must not retry blindly.
