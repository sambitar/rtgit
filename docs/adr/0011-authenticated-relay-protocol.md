# Authenticated relay protocol, mandatory routing, and local vs. cloud selection

RTGit's original relay was an unauthenticated, global WebSocket fan-out with a single 200-message ring buffer. That leaves cloud deployments open to outsider injection, spam, cross-repository leakage, and silent replay loss, while making relay usage optional and ambiguous between local and cloud environments.

Decision: define `rtgit-relay/1` while keeping Git as the single source of truth (ADR 0005) and participant signing keys pinned in `.rtgit/registry.json` as the sole identity root (ADR 0002):

1. **Mandatory relay usage**:
   - Repositories must configure at least one relay in `.rtgit/config.json` (or auto-provision a loopback relay for local-only repositories).
   - Write, session, join, and announcement commands perform a relay handshake before proceeding and fail loudly if no configured relay is reachable.
   - Read-only local commands (`status`, `audit`, `validate`) remain usable offline.

2. **Deterministic local vs. cloud selection**:
   - `.rtgit/config.json` supports typed relay entries (`url`, `mode`: `"local" | "cloud"`, `priority`) and `relay_policy.mode`: `"auto" | "local" | "cloud"`.
   - In `"auto"` mode, a local/file remote selects a loopback relay (auto-starting one on `127.0.0.1` if absent); a remote Git host selects a configured cloud relay.
   - Cloud relays must use `wss://` (TLS). Plain `ws://` is restricted to loopback hosts (`127.0.0.1`, `::1`, `localhost`).

3. **Outsider-injection defense on cloud relays**:
   - **Handshake challenge-response**: client sends `hello` (`protocol`, `repository_id`, `participant_id`, `client_nonce`); relay responds with `challenge` (`relay_nonce`, `issued_at`); client signs `(repository_id, relay_nonce, client_nonce, issued_at)` with its pinned SSH/PGP key in `auth`.
   - **Read-only registry verification**: the relay mirrors `.rtgit/registry.json` (and optional `.rtgit/join-policy.json`) from Git. Unknown participants are rejected at handshake, except bounded, rate-limited `registry.joined` connections when `join-policy.json` permits self-join.
   - **Optional outer bearer/HMAC gate**: cloud relays may require an upgrade token so unauthenticated traffic cannot trigger signature verification work.
   - **Relay-side validation before fan-out**: enforce payload size limits (64 KiB), `repository_id` match, `participant_id` binding to the authenticated socket, valid envelope signature, `event_id` deduplication, and timestamp skew checks (±5 minutes).
   - **Defense in depth**: clients continue to verify every received announcement locally against Git.

4. **Protocol mechanics (`rtgit-relay/1`)**:
   - Framed JSON envelopes with `type`, `repository_id`, monotonic per-repo `seq`, `event_id`, `received_at`, and signed `payload`.
   - Control frames: `hello`, `challenge`, `auth`, `welcome`, `resume` (`after_seq`), `ack`, `ping`/`pong`, and typed `error` codes (`unauthorized`, `rate_limited`, `bad_envelope`, `repo_mismatch`, `slow_consumer`, `resync_required`).
   - Strict per-repository broadcast channels and bounded replay buffers. If a client's `after_seq` is older than the buffer, the relay returns `resync_required` so the client falls back to `git fetch`.
   - Heartbeat liveness aligned with `sessions.heartbeat_ms` / `sessions.lease_ms`, ephemeral presence tracking, per-client rate limits, and eviction of slow consumers rather than silent lag.

Alternatives rejected:

- Relay-issued user accounts or OAuth sessions as the primary identity. They duplicate Git signing keys and create a second authority.
- Silent fallback to unauthenticated broadcast when a cloud relay rejects a client. It reopens outsider injection.
- Single global relay buffer. It leaks events across repositories and loses ordering on reconnect.

Consequences:

- The relay remains replaceable and restartable with zero loss of authoritative state.
- Revocation takes effect on the cloud relay as soon as it refreshes `.rtgit/registry.json` from Git.
- Existing `schemas/announcement.schema.json` must be brought into sync with all event kinds emitted by `src/announce.rs`, alongside a new relay-protocol schema.
