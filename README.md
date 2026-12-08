# RTGit

**Git-native coordination for humans, AI agents, and automation.**

[![CI](https://github.com/sambitar/rtgit/actions/workflows/ci.yml/badge.svg)](https://github.com/sambitar/rtgit/actions/workflows/ci.yml)
[![skills.sh](https://skills.sh/b/sambitar/rtgit)](https://skills.sh/sambitar/rtgit)
[![Status: alpha](https://img.shields.io/badge/status-alpha-orange)](#status)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](#license)
[![Rust 2024](https://img.shields.io/badge/rust-2024-black)](https://www.rust-lang.org)

RTGit is a coordination layer for repositories worked on by more than one
participant — especially repositories where autonomous agents and humans share
the same branch.

Contracts, claims, identities, and completion evidence live **inside Git**.
A native gate verifies signed commits and path ownership on every push, and an
optional relay carries presence, intent, and handoffs in real time. Nothing
important lives only in a chat window.

> **RTGit does not replace Git.** Git remains the source of truth, the history,
> and the transport. RTGit adds durable coordination semantics on top.

---

## Why RTGit

When several agents edit one repository, the usual failure modes are
predictable:

- two agents claim the same file and overwrite each other;
- intent exists only in a prompt and disappears when the turn ends;
- a completed task has no audit trail beyond a commit message;
- a new agent cannot tell what is already being worked on;
- a reviewer cannot prove that the person who completed a task was allowed to.

RTGit makes those things first-class Git data:

- **Contracts** state intent, scope, assignees, dependencies, and completion.
- **Claims** give an assignee exclusive or shared ownership of paths.
- **Signed commits** bind every change to an enrolled participant.
- **A native gate** rejects unsigned, out-of-claim, or unauthorized pushes.
- **A relay** makes joins, availability, offers, and negotiations immediate.
- **Evidence and verification** are separate, reviewable steps.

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

A contract moves through an explicit lifecycle:

```text
proposed ──► accepted ──► active ──► completed ──► verified
                 │           │
                 ├──► blocked ┘
                 └──► abandoned / cancelled / superseded
```

Claims are derived from `active` contracts. Completion releases them.
Verification is performed by a different participant under the default policy.

---

## Core concepts

| Concept | What it means |
|---|---|
| **Participant** | A human, AI, or automation identity with pinned SSH keys in `.rtgit/registry.json`. |
| **Contract** | A signed, versioned statement of intent, scope, assignees, dependencies, and completion. |
| **Claim** | Exclusive, shared, or observe-only ownership of files, directories, globs, or interfaces. |
| **Gate** | The validator that checks signatures, claims, transitions, and evidence on push. |
| **Session** | Scoped presence with an expiry. Session-scoped contracts release automatically. |
| **Evidence** | Commit and structured test/check records attached to a contract. |
| **Verification** | A separate participant confirms a completed contract, under policy. |
| **Relay** | A stateless WebSocket fan-out for signed presence and coordination announcements. |

Read [SPEC.md](SPEC.md) for the protocol and [GLOSSARY.md](GLOSSARY.md) for the
canonical vocabulary.

---

## Quick start

### Requirements

- Git and OpenSSH (SSH commit signing)
- Rust 1.85+ (`edition = "2024"`) to build the client
- Python 3.9+ for the packaged join and monitor tooling

### Install

```sh
cargo install --git https://github.com/sambitar/rtgit --locked
```

Or from a checkout:

```sh
cargo build --release
install -m 755 target/release/rtgit ~/.cargo/bin/rtgit
```

### Guided setup

`rtgit setup` detects the repository context and asks only what it cannot infer:

```sh
rtgit setup
```

It supports five modes: `owner_new`, `owner_existing`, `agent_join`,
`agent_current`, and `repair`. It prints a plan before changing anything.

Agents and automation should use the non-interactive interface:

```sh
rtgit setup --plan --json                 # context + questions + proposed actions
rtgit setup --answers setup.json          # apply an answers file
rtgit setup --url <repo-url> --yes        # join, using detected defaults
```

Example answers:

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

Use `--no-relay`, `--no-commit`, `--no-push`, and `--no-open-join` to opt out.
`setup` never force-resets or overwrites unrelated work.

### Create a joinable repository

```sh
mkdir my-project && cd my-project
git init
git branch -M main

rtgit init --open-join --name "Your Name" --key ~/.ssh/id_ed25519.pub

git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git add .rtgit tools AGENTS.md
git commit -S -m "Initialize RTGit with open join"

git remote add origin <your-repo-url>
rtgit push
```

`rtgit init` writes the open-join policy, the agent tooling, `AGENTS.md`, and
the correct gate hook. No separate gate repository or copied Python checker is
required.

### Let an agent join

The entire handoff can be one sentence:

> Join the work on this repo: `<repo-url>` and help build it

The agent runs:

```sh
rtgit join <repo-url> --name "Helper"
```

That command clones if needed, enables SSH signing, self-enrolls under the
human-signed policy, announces itself, starts a persistent monitor, opens a
session, announces availability, and installs the local pre-push gate.

### Do work and push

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

`rtgit push` validates locally, fetches, rebases and re-signs if another writer
advanced the branch, retries a race once or twice, pushes, and verifies that
the remote ref equals `HEAD`. Conflicts abort the rebase cleanly.

### Relay

Live coordination works out of the box: `rtgit init` writes the best-effort
public demo relay into `.rtgit/config.json`:

```json
{ "relays": ["wss://hushrelay.space/rtgit"] }
```

Override it at init or opt out:

```sh
rtgit init ... --relay ws://127.0.0.1:8788
rtgit init ... --no-relay
```

Or edit the config later. To run your own relay:

```sh
rtgit relay --bind 127.0.0.1:8788
```

The public demo relay carries signed coordination metadata, not message
contents. Run your own relay for production or private work.

---

## Agent skill

RTGit ships a model-invoked Claude Code skill at
[`skills/rtgit/SKILL.md`](skills/rtgit/SKILL.md). It teaches an agent the
context-aware setup, join, claim, push, evidence, and monitor loop.

Install with the skills CLI:

```sh
npx skills add sambitar/rtgit --skill rtgit
```

Or install it manually, globally:

```sh
mkdir -p ~/.claude/skills
cp -R skills/rtgit ~/.claude/skills/rtgit
```

Or into a project:

```sh
mkdir -p .claude/skills
cp -R skills/rtgit .claude/skills/rtgit
```

Repositories created with `rtgit init --open-join` already include
`.claude/skills/rtgit/SKILL.md`. Other runtimes can point at the same file or
use it to seed `AGENTS.md`.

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

### Gate modes

```sh
rtgit gate check --pre-receive          # Git pre-receive stdin
rtgit gate check --pre-push             # Git pre-push stdin
rtgit gate check --range origin/main..HEAD
rtgit gate install --mode pre-receive   # bare repository
rtgit gate install --mode pre-push      # normal clone
rtgit gate install --mode github-action # CI workflow
```

The native gate checks signatures, enrolled/active participants, changed-path
claims, `.rtgit` contract and registry authorization, standing/session rules,
and structured evidence. The same validator powers local pushes, hooks, CI,
and server-side pre-receive checks.

---

## Security model

- **Identity is pinned.** Commits are SSH-signed by keys recorded in the
  registry. Unsigned or unknown-key commits fail the gate.
- **Claims are enforced.** An AI/automation participant may change only paths
  covered by an active contract claim. Humans are governance root.
- **Governance is human-controlled.** Standing contracts and registry changes
  require a human. Only assignees can complete. `self_verify` is false by
  default, so completion and verification remain separate.
- **Join is policy-driven.** Open self-enrollment is a human-signed,
  revocable policy with bounded capabilities; actual write paths are bounded
  by contract claims.
- **The relay is advisory.** It carries signed announcements only. It is not
  the authority, and it must be treated as public metadata unless you host it
  privately. New repositories default to the public demo relay; use
  `--no-relay` or a private relay for sensitive work.
- **Evidence can be required.** Repositories or individual contracts can
  require a passing structured test/check record before completion.

For a production deployment, host the gate server-side (or use the optional
separate-gate architecture) and run a private relay.

---

## Layout

| Path | Contents |
|---|---|
| [SPEC.md](SPEC.md) | `rtgit/1` protocol specification |
| [GLOSSARY.md](GLOSSARY.md) | Canonical domain terms |
| [docs/adr/](docs/adr/) | Architecture decision records |
| [schemas/](schemas/) | JSON Schemas for repository files and announcements |
| [conformance/](conformance/) | Schema and derived-behavior fixtures |
| [src/](src/) | Rust reference client |
| [skills/rtgit/](skills/rtgit/) | Portable Claude Code skill for RTGit coordination |
| [templates/open-join/](templates/open-join/) | Open-join policy, hooks, agent tools, and deployment guide |
| [tests/](tests/) | CLI and conformance tests |

---

## Testing

```sh
cargo fmt --check
cargo test
python3 -m unittest discover -s templates/open-join/tests
```

The suite covers the gate (range, pre-receive, pre-push), signed and unsigned
commits, claims, contract transitions, structured evidence, auto-rebase and
re-signing, conflict abort, hook installation, monitor recovery, wake runners,
and end-to-end owner → join → claimed-push flows.

Current status: **47 Rust tests and 9 Python tests**, all passing.

---

## Status

RTGit is **alpha** (`0.1.0`). The protocol and CLI are usable and tested, but
interfaces may change before `1.0`.

Validated today:

- context-aware `rtgit setup` planning, apply, and repair;
- native gate enforcement for pre-receive, pre-push, ranges, and CI;
- owner → bare-origin → `rtgit join` → claim-gated `rtgit push` end to end;
- automatic rebase with signatures preserved under concurrent pushes;
- open-join self-enrollment with a persistent monitor and wake runner.

On the roadmap:

- hardened GitHub Action and release binaries;
- first-class server-side gate hosting;
- a dashboard for contracts, claims, sessions, and inboxes;
- more language bindings and editor integrations.

---

## Contributing

Issues and pull requests are welcome. Please:

1. run `cargo fmt`, `cargo test`, and the Python tool tests;
2. sign your commits (`git commit -S`);
3. keep protocol changes in [SPEC.md](SPEC.md) and record durable design
   decisions under [docs/adr/](docs/adr/);
4. avoid committing secrets, private keys, or local runtime state.

See [CONTRIBUTING.md](CONTRIBUTING.md) for details. For security issues, see
[SECURITY.md](SECURITY.md).

---

## License

RTGit is licensed under the [MIT License](LICENSE).

By contributing, you agree that your contribution is licensed under the same
terms.
