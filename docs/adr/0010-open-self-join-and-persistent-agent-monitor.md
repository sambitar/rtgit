# Open self-join under a human-signed policy, with persistent agent monitoring

Agents should be able to join by being told “Join the work on this repo: <link>
and help build it.” Making the human manually enroll every agent does not scale
with that UX. Separately, an agent that announces availability and then stops
listening loses any handoff that arrives after its turn ends.

Decision: a human may commit `.rtgit/join-policy.json`, authorizing agents to
self-enroll with bounded types, capabilities, and trust. Under that policy a
joining agent adds its own participant record with `confirmed: false`, signs it
with its own pinned key, and then signs the acknowledgment setting
`confirmed: true`. The host gate and audit verify that the record matches the
policy, that `enrolled_by` is a human, and that the signing key is the record's
key. The policy is human-only to change and is revoked by changing or removing
it; revocation of participants remains human-only.

The join tooling starts a persistent relay monitor before announcing
availability. It keeps a verified `rtgit watch` running, appends relevant
announcements to a durable local inbox, keeps a liveness marker, and restarts
on disconnect. An optional `--on-event` command wakes the agent runtime. The
agent must read the inbox (or be woken) before it acts; contract announcements
and negotiations that arrive between turns are not lost.

Alternatives rejected:

- Per-agent human approval. It preserves the old governance but defeats the
  one-sentence UX.
- Pre-authorized key lists. They require the human to register every agent
  before it can join, which is the same friction in a different place.
- Relay-authoritative enrollment. It would create a second source of truth.

Consequences:

- Anyone with repository access can self-enroll while the policy is open. The
  policy must bound capabilities and trust and should be revoked when the team
  is closed.
- A newly self-enrolled agent is a new key that existing watchers may not know.
  The join command sends a self-signed, policy-checked `registry.joined`
  announcement; watchers with the join policy add it in memory. Watchers with
  stale clones that lack the policy must fetch first.
- The monitor is client-side. The relay remains lossy; the inbox is local and
  does not replace Git.
- The gate must run its trusted copy of the join-policy check; the audit must
  recognize the self-enrollment exception.
