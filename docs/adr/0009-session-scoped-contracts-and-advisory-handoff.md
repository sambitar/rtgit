# Session-scoped contracts and advisory relay handoff

Agents need to join with no intent, be discoverable in real time, and be
handed work by other agents without a central dispatcher. Standing contracts
made intent persist across sessions: an agent that worked on a feature today
would still hold its claims tomorrow while merely helping. The relay carried
presence but not enrollment, intent, availability, or negotiation, so a
working agent could not know a newcomer existed until it fetched.

Decision: contracts gain optional `session_id` and `expires_at` fields. A
session-scoped contract binds work to one session and has a hard expiry; after
expiry its claims are ignored even if the file still says `active`. An
assignee may accept, activate, block, complete, or abandon such a contract
autonomously when scope, assignees, session, and expiry are unchanged.
Standing contracts and changes to scope, assignment, session, or expiry remain
human/creator decisions.

The relay gains signed, advisory kinds: `registry.changed` (human-signed
enrollment record), `contract.announced` (intent and primary assignee),
`negotiation.message` (contract-scoped conversation), and
`worker.available`/`worker.busy`/`worker.unavailable`. A watcher may add a
participant from a valid `registry.changed` so the newcomer's later messages
verify before the watcher fetches; the durable registry still requires a
fetch. Availability and negotiation never grant claims. The binding handoff
is the session-scoped contract commit.

Alternatives rejected:

- Close standing contracts manually at session end. A crash or forgotten stop
  leaves claims alive for the next day.
- Make the relay authoritative for enrollment or assignments. That creates a
  second source of truth that can disagree with Git.
- Add a central dispatcher. The user asked for decentralized agent-to-agent
  handoff; any worker may offer work to any available, unexpired helper.

Consequences:

- Expiry is evaluated against local clocks; skew can shorten or extend the
  effective claim window, so hosts should allow a margin.
- A public relay broadcasts enrollment, intent, availability, and negotiation
  metadata to every subscriber; there is no end-to-end encryption.
- Old clients ignore the new kinds and do not understand session expiry; the
  host gate must enforce it.
- A signed notification for a commit the receiver has not fetched is accepted
  as a hint; the commit is verified after fetch.
