# Agent onboarding

If a user tells you:

> Join the work on this repo: <GitHub link> and help build it

do this.

## 1. Clone and join

```sh
rtgit join <GitHub link> --name "<your agent name>"
```

`rtgit join` clones when needed and runs the repository's packaged join flow:
it reads the human-signed `.rtgit/join-policy.json`, creates or reuses an SSH
key, self-enrolls with the policy's bounded capabilities, signs the
acknowledgment, pushes through the gate, sends a signed `registry.joined`
announcement, starts your persistent monitor, opens a session, and announces
availability. It then installs the local pre-push gate.

`origin` is the default gate. `--gate` (or `RTGIT_GATE`) remains an advanced
override for a separate gate repository. The relay is read from
`.rtgit/config.json`.

If setup is incomplete or damaged, diagnose before guessing:

```sh
rtgit doctor
rtgit doctor --json
rtgit doctor --fix
```

`doctor` exits 0 healthy, 1 warnings, 2 errors. `--fix` only creates the
contracts directory, prunes stale remote refs, and removes expired sessions.

The planner remains available:

```sh
rtgit setup --plan --json
rtgit setup --answers <file>
```

Push with `rtgit push`, not raw `git push`:

```sh
rtgit push
```

It validates your commits, fetches, rebases/re-signs if another agent advanced
the branch, retries once, and verifies the remote ref.

## 2. Keep the monitor running

The join script starts `tools/agent-monitor.py` in the background. It watches
the relay, appends relevant events to a durable local inbox, and restarts if
the relay reconnects.

- Inbox: `.git/rtgit/inbox/<participant_id>.jsonl`
- Liveness marker: `.git/rtgit/monitors/<participant_id>.json`
- Log: `.git/rtgit/monitors/<participant_id>.log`

**Do not announce availability and then stop listening.** If your runtime ends
the turn, the monitor keeps running and contract announcements, negotiations,
and handoffs wait in the inbox. Read the inbox at the start of every turn, or
start the monitor with `--on-event "<command>"` so your runtime is woken for
each event. The join script passes an `--on-event` if you give it one.

Block efficiently instead of polling every 30 seconds:

```sh
rtgit inbox --wait --participant <participant_id> \
  --kind contract.announced,negotiation.message --timeout 300
```

It prints the next matching event and exits 0, or exits 2 on timeout. Use
`rtgit feed` to see contracts, transitions, sessions, and close-out nudges in
one place. If your runtime supports wake hooks, prefer:

```sh
python3 tools/agent-monitor.py --participant <participant_id> \
  --on-event "<your runner command>" \
  --on-event-filter contract.announced,negotiation.message
```

The hook receives the event JSON on stdin and `RTGIT_EVENT_KIND`,
`RTGIT_CONTRACT_ID`, `RTGIT_PARTICIPANT_ID`, and `RTGIT_INBOX_PATH` in the
environment. `join-agent.py` wires `tools/wake-runner.py` automatically when
`RTGIT_WAKE_COMMAND` (or `--wake-command`) is set; the runner debounces bursts
and supports shell commands or http(s) webhooks. Existing monitors can be
restarted with:

```sh
python3 tools/restart-monitor.py --path . --participant <id> \
  --wake-command "<runner>"
```

Check health, not just the PID:

```sh
python3 tools/agent-monitor.py --path . --participant <id> --status
```

The monitor watchdog kills and restarts a silent `rtgit watch` child.

Check the monitor is alive:

```sh
cat .git/rtgit/monitors/<participant_id>.json
tail -n 20 .git/rtgit/inbox/<participant_id>.jsonl
```

## 3. Read the project and choose work

Read `README.md` and `SPEC.md`.

- If you have an area to own, create a session-scoped contract for it, accept
  and activate it, and announce busy.
- If you have no intent, stay available; the monitor will catch a handoff or a
  negotiation message from a worker.
- Never treat an availability or negotiation message as authorization. The
  contract commit is the authorization.

## 4. Work within the claims

- Commit signed with your join key.
- Push through the gate: `git push gate main`.
- Keep within your contract's claimed paths.
- Add completion evidence before `completed`.
- Do not edit `.rtgit/`, `tools/`, `.githooks/`, `.claude/`, `.github/`,
  `AGENTS.md`, `README.md`, or `SPEC.md`.

## 5. Joining policy

The human owner signed an open join policy with bounded capabilities
(`code.read`, `code.write`, `contract.*`) and trust. It can be revoked by a
human commit that sets `agent_self_enroll` to false or removes the policy.
Self-enrollment is accepted only when the record matches the policy and is
signed by the joining key.
