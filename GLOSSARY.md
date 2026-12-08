# RTGit

A coordination protocol for humans and AI/automation participants working in the same repository. It makes intentions, commitments, and temporary resource claims visible before they collide, and it coordinates intentions rather than controlling participants.

## Language

**Participant**:
A registered human, AI, or automation entity that can hold sessions and contracts.
_Avoid_: Agent, worker

**Contract**:
A durable declaration of intended work: what will be done, which resources it touches, what it depends on, and how completion is evidenced.
_Avoid_: Task, ticket, work order

**Contract revision**:
One recorded version of a contract; earlier versions remain in history and are never rewritten.
_Avoid_: Update, edit

**Verification**:
An authorized participant's confirmation that a completed contract's evidence satisfies its expected outputs.
_Avoid_: Approval, sign-off

**Claim**:
A participant's advisory declaration of how it intends to relate to a resource — exclusively, collaboratively, or as an observer.
_Avoid_: Lock, reservation, hold

**Dependency**:
A condition outside a contract that must hold for its work to be valid, such as another contract, a resource, an interface, or an external system.
_Avoid_: Assumption, prerequisite

**Session**:
A temporary period during which a participant is actively present in the repository.
_Avoid_: Connection, instance

**Announcement**:
A live, non-authoritative signal that a commit or session event happened, used to know when to fetch or re-evaluate; it carries no state of its own.
_Avoid_: Event, broadcast

**Project map**:
The human-governed record of typed relationships among a repository's resources.
_Avoid_: Dependency graph, topology

**Relation**:
A typed link between two resources in the project map, proposed by any participant and approved by a human.
_Avoid_: Edge, link

**Registry**:
The authoritative record of enrolled participants and their enrollment state — capabilities, trust, and keys.
_Avoid_: Roster, worker list

**Relay**:
A non-authoritative transport that distributes live signals; it never decides identity, permission, claim validity, or contract state.
_Avoid_: Server, broker, coordinator

**Session-scoped contract**:
A contract bound to a session with a hard expiry; its claims stop at `expires_at`, and an assignee may accept, activate, complete, or abandon it without a human as long as its scope and assignment are unchanged.
_Avoid_: Temporary contract, ephemeral claim

**Enrollment announcement**:
A signal carrying a new participant's registry record that lets a watcher recognize that participant before its next fetch: human-signed `registry.changed`, or self-signed, join-policy-checked `registry.joined`.
_Avoid_: Join message, registration event

**Intent announcement**:
A signed signal carrying a contract's ID, status, summary, and primary assignee, used to communicate what work exists and who owns it.
_Avoid_: Task message, assignment event

**Negotiation message**:
A signed, advisory message about a contract; it can propose or discuss work but never grants a claim or changes durable state.
_Avoid_: Chat, command

**Availability announcement**:
A signed signal that a participant is available, busy, or unavailable for handoff; it is advisory and expires.
_Avoid_: Status, presence

**Handoff**:
The act of offering work to an available participant through a session-scoped contract; the contract commit is binding, while the availability and negotiation signals are advisory.
_Avoid_: Assignment, delegation

**Open join policy**:
A human-signed, revocable repository policy that lets agents self-enroll with bounded types, capabilities, and trust; the gate and audit verify that a self-enrollment matches it.
_Avoid_: Open registration, auto-approval

**Agent monitor**:
A persistent, verified relay subscription that keeps listening across an agent's turn boundaries and restarts after disconnects.
_Avoid_: Listener, daemon

**Inbox**:
An agent's durable local record of relevant announcements received by its monitor while it was not acting.
_Avoid_: Queue, mailbox
