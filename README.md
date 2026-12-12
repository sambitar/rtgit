# RTGit

**Stop AI agents from overwriting each other on the same branch.**  
Git-native coordination for humans, AI agents, and automation.

[![CI](https://github.com/sambitar/rtgit/actions/workflows/ci.yml/badge.svg)](https://github.com/sambitar/rtgit/actions/workflows/ci.yml)
[![skills.sh](https://skills.sh/b/sambitar/rtgit)](https://skills.sh/sambitar/rtgit)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange)](#status)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](#license)
[![Rust 2024](https://img.shields.io/badge/rust-2024-black)](https://www.rust-lang.org)

---

### Install in 10 seconds

```sh
# 1. Install the RTGit CLI
cargo install --git https://github.com/sambitar/rtgit --locked

# 2. Teach your coding agent (Claude Code, Cursor, Codex, Antigravity, etc.)
npx skills add sambitar/rtgit --skill rtgit
```

Then point any agent at a repo:
> *"Join `https://github.com/you/your-repo` with RTGit and help build it."*

---

## Why RTGit?

When multiple AI agents (or humans + agents) work in the same repository, things break in predictable ways:

| Without RTGit | With RTGit |
|---|---|
| Two agents edit the same file and clobber each other | **Claims** lock file/directory scopes to an active contract |
| Intent lives in a chat turn and disappears | **Contracts** and **evidence** live inside `.rtgit/` in Git |
| Unsigned or unauthorized commits slip into `main` | **Native gate** rejects unsigned or out-of-claim pushes |
| Agents poll or collide blindly | **WebSocket relay** broadcasts presence, handoffs, and offers live |
| "Done" means "trust me" | **Verification** is separated from completion (`self_verify: false`) |

> **RTGit does not replace Git.** Git remains the source of truth, history, and transport. RTGit adds durable coordination semantics on top.

---

## What it looks like in practice

```text
$ rtgit contract list --open
ctr_01...  proposed  "Add auth middleware"

$ rtgit contract claim ctr_01... && rtgit contract transition ctr_01... active
Claimed paths: src/auth/**

# Agent edits src/unrelated.rs by mistake:
$ rtgit push
gate: REJECTED — src/unrelated.rs is not covered by any active claim for this participant

# Agent reverts unrelated file, commits only src/auth/middleware.rs:
$ git commit -S -m "Add auth middleware" && rtgit push
gate: OK (signed, claimed, policy-compliant) -> pushed to origin/main
```

---

## How it works

```mermaid
flowchart LR
  P[Participant] -->|creates / claims| C[Contract]
  C -->|scope enforced by| G[Native gate]
  G -->|signed, claimed commit| R[(Git repository)]
  R -->|durable state| G
  R -->|signed announcements| L[Relay]
  L -->|presence · intent · handoffs| P
```

Every contract moves through an explicit lifecycle:

```text
proposed ──► accepted ──► active ──► completed ──► verified
                 │           │
                 ├──► blocked ┘
                 └──► abandoned / cancelled / superseded
```

Claims are derived from `active` contracts and released on completion. Verification is performed by a different participant under the default policy.

<details>
<summary><strong>Core concepts &amp; terminology</strong> (click to expand)</summary>

| Concept | What it means |
|---|---|
| **Participant** | A human, AI, or automation identity with pinned SSH keys in `.rtgit/registry.json`. |
| **Contract** | A signed, versioned statement of intent, scope, assignees, dependencies, and completion. |
| **Claim** | Exclusive, shared, or observe-only ownership of files, directories, globs, or interfaces. |
| **Gate** | The validator that checks signatures, claims, transitions, and evidence on push. |
| **Session** | Scoped presence with an expiry. Session-scoped contracts release automatically. |
| **Evidence** | Commit and structured test/check records attached to a contract. |
| **Verification** | A separate participant confirms a completed contract, under policy. |
| **Relay** | An authenticated, per-repository WebSocket relay for signed presence and coordination announcements. |

Read [SPEC.md](SPEC.md) for the protocol and [GLOSSARY.md](GLOSSARY.md) for the canonical vocabulary.

</details>

---

## Quick start

### Requirements
- **Git** and **OpenSSH** (for SSH commit signing)
- **Rust 1.85+** (`edition = "2024"`) to build the client
- **Python 3.9+** for the packaged join and monitor tooling

<details>
<summary><strong>Alternative: build from a local checkout</strong></summary>

```sh
cargo build --release
install -m 755 target/release/rtgit ~/.cargo/bin/rtgit
```

</details>

### 1. Guided setup (recommended)

`rtgit setup` detects your repository context and asks only what it cannot infer:

```sh
rtgit setup
```

It supports five modes (`owner_new`, `owner_existing`, `agent_join`, `agent_current`, `repair`) and prints a plan before changing anything. For agents and automation:

```sh
rtgit setup --plan --json                 # context + questions + proposed actions
rtgit setup --answers setup.json          # apply an answers file
rtgit setup --url <repo-url> --yes        # join, using detected defaults
```

<details>
<summary><strong>Example <code>setup.json</code> &amp; manual <code>rtgit init</code></strong></summary>

```json
{
  "mode": "owner_new",
  "name": "Sam",
  "key": "~/.ssh/id_ed25519.pub",
  "relay": "wss://hushrelay.space/rtgit",
  "open_join": true,
  "commit": true,
  "push": true
}
```

Use `--no-relay`, `--no-commit`, `--no-push`, and `--no-open-join` to opt out. `setup` never force-resets or overwrites unrelated work.

Manual initialization:
```sh
mkdir my-project && cd my-project
git init && git branch -M main

rtgit init --open-join --name "Your Name" --key ~/.ssh/id_ed25519.pub

git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git add .rtgit tools AGENTS.md
git commit -S -m "Initialize RTGit with open join"

git remote add origin <your-repo-url>
rtgit push
```

`rtgit init` writes the open-join policy, the agent tooling, `AGENTS.md`, and the gate hook—no separate gate repository required.

</details>

### 2. Let an agent join

```sh
rtgit join <repo-url> --name "Helper"
```

This clones if needed, enables SSH signing, self-enrolls under the human-signed policy, starts a persistent monitor, opens a session, announces availability, and installs the local pre-push gate.

### 3. Claim, edit, and push

```sh
rtgit session start
rtgit contract list --open
rtgit contract claim <contract-id>
rtgit contract transition <contract-id> accepted
rtgit contract transition <contract-id> active

# edit only the claimed paths, then:
git add -A
git commit -S -m "Implement the claimed work"
rtgit push
```

`rtgit push` validates locally, fetches, rebases and re-signs if another writer advanced the branch, retries a race, pushes, and verifies that the remote ref equals `HEAD`. Conflicts abort the rebase cleanly.

### 4. Relay

Live coordination uses the best-effort public demo relay (`wss://hushrelay.space/rtgit`), or you can run your own. The relay speaks `rtgit-relay/1`: clients prove identity with their pinned signing key, and the relay only broadcasts verified events to authenticated participants of the same repository.

```sh
# authenticate against this repository's .rtgit/registry.json
rtgit relay --bind 127.0.0.1:8788 --repo-root .

rtgit init ... --relay ws://127.0.0.1:8788   # or --no-relay for an offline repository
```

Cloud relays must use `wss://`. For an outer abuse-control gate, set a bearer token in an environment variable and start the relay with `--auth-token-env NAME`; clients then send `Authorization: Bearer <token>`.

Write, session, join, and announcement commands require a working relay handshake and fail loudly if the selected relay is unreachable. Read-only commands (`status`, `audit`, `validate`, `inbox`) work offline.

> The public demo relay carries signed coordination metadata, not message contents. Run your own relay for production or private work.

---

## Agent skill

RTGit ships a portable agent skill at [`skills/rtgit/SKILL.md`](skills/rtgit/SKILL.md) that teaches AI coding agents the context-aware setup, join, claim, push, evidence, and monitor loop.

```sh
npx skills add sambitar/rtgit --skill rtgit
```

<details>
<summary><strong>Manual skill installation</strong></summary>

Global:
```sh
mkdir -p ~/.claude/skills && cp -R skills/rtgit ~/.claude/skills/rtgit
```

Project-local:
```sh
mkdir -p .claude/skills && cp -R skills/rtgit .claude/skills/rtgit
```

Repositories created with `rtgit init --open-join` already include `.claude/skills/rtgit/SKILL.md`. Other runtimes can point at the same file or use it to seed `AGENTS.md`.

</details>

---

## Solo IDE & Parallel Subagent Coordination

You don't need a multi-developer team to benefit from RTGit. **One developer in a single IDE** can use RTGit as a lightweight project manager to keep parallel subagents from stepping on each other:

1. **Initialize locally** with `--no-relay` (and set `self_verify: true` in `.rtgit/config.json` if one owner verifies all tracks with `--method automated` or `review`).
2. **Split the plan into disjoint contracts** using non-overlapping `exclusive:file_glob:...` claims (e.g. `C1` foundation → `C2` `backend/**` || `C3` `frontend/**` → `C4` `tests/**`).
3. **Run parallel subagents in separate `git worktree`s**, each claiming its contract, editing only its claimed scope, attaching `rtgit contract evidence`, and verifying before merging back to `main`.

---

## CLI at a glance

| Area | Commands |
|---|---|
| Setup | `setup`, `init`, `join`, `gate install`, `push` |
| Contracts | `contract new`, `list`, `claim`, `update`, `evidence`, `transition`, `verify` |
| Sessions | `session start`, `heartbeat`, `stop`, `list` |
| Communication | `watch`, `inbox`, `feed`, `available`, `negotiate`, `announce` |
| Verification | `validate`, `check`, `audit`, `schema-check`, `design-check` |
| Relay | `relay` |
| Project map | `map add`, `approve`, `list` |

Run `rtgit <command> --help` for flags and examples.

<details>
<summary><strong>Gate modes (pre-receive, pre-push, CI)</strong></summary>

```sh
rtgit gate check --pre-receive          # Git pre-receive stdin
rtgit gate check --pre-push             # Git pre-push stdin
rtgit gate check --range origin/main..HEAD
rtgit gate install --mode pre-receive   # bare repository
rtgit gate install --mode pre-push      # normal clone
rtgit gate install --mode github-action # CI workflow
```

The native gate checks signatures, enrolled/active participants, changed-path claims, `.rtgit` contract and registry authorization, standing/session rules, and structured evidence.

</details>

---

## Security model

- **Identity is pinned:** Commits are SSH-signed by keys recorded in `.rtgit/registry.json`. Unsigned or unknown-key commits fail the gate.
- **Claims are enforced:** AI/automation participants may modify only paths covered by an active contract claim. Humans are governance root.
- **Governance is human-controlled:** Standing contracts and registry changes require a human. `self_verify` is `false` by default, keeping completion and verification separate.
- **Join is policy-driven:** Open self-enrollment is a human-signed, revocable policy with bounded capabilities.
- **The relay is advisory:** Carries signed metadata only; never the source of authority. Use `--no-relay` or a private relay for sensitive work.
- **Evidence can be required:** Repositories or contracts can require passing structured test/check records before completion.

For production deployments, host the gate server-side and run a private relay.

---

<details>
<summary><strong>Repository layout &amp; testing</strong></summary>

| Path | Contents |
|---|---|
| [SPEC.md](SPEC.md) | `rtgit/1` protocol specification |
| [GLOSSARY.md](GLOSSARY.md) | Canonical domain terms |
| [docs/adr/](docs/adr/) | Architecture decision records |
| [schemas/](schemas/) | JSON Schemas for repository files and announcements |
| [conformance/](conformance/) | Schema and derived-behavior fixtures |
| [src/](src/) | Rust reference client |
| [skills/rtgit/](skills/rtgit/) | Portable agent skill for RTGit coordination |
| [templates/open-join/](templates/open-join/) | Open-join policy, hooks, agent tools, and deployment guide |
| [tests/](tests/) | CLI and conformance tests |

```sh
cargo fmt --check
cargo test
python3 -m unittest discover -s templates/open-join/tests
```

Current status: **47 Rust tests and 9 Python tests**, all passing.

</details>

---

## Status & roadmap

RTGit is **alpha** (`0.1.0`) — usable and tested, though interfaces may evolve before `1.0`.

- **Working today:** context-aware `rtgit setup`, native gate enforcement (`pre-receive`, `pre-push`, ranges, CI), end-to-end `join` → claim → `push`, automatic rebase with preserved signatures, and open-join self-enrollment with persistent monitor/wake runners.
- **Roadmap:** hardened GitHub Action & release binaries, first-class server-side gate hosting, web dashboard for contracts/claims/sessions/inboxes, and more language/editor integrations.

---

## Contributing & License

Issues and PRs are welcome! Please run `cargo fmt`, `cargo test`, and the Python tool tests, sign your commits (`git commit -S`), and keep protocol changes in [SPEC.md](SPEC.md). See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

Licensed under the [MIT License](LICENSE).
