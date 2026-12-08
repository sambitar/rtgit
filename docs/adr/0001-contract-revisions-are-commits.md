# Contract revisions are Git commits

RTGit stores every contract as a file in the repository, and every revision of a contract is a Git commit: revision identity is the commit SHA, ordering is the file's history, and optimistic concurrency is delegated to Git — a stale update surfaces as a merge conflict or a rejected non-fast-forward push. Application-level revision numbers, content hashes, custom signatures, and compare-and-swap were rejected because they duplicate Git's versioning with a second source of truth.

Consequences:

- Concurrent edits merge like any other file; the merge is the explicit reconciliation step, and no revision is silently overwritten.
- Signature proofs use Git's signed commits; a custom signed envelope remains only where Git has no artifact (relay notifications).
- Human-readable revision ordinals, if needed, are derived from history and are never authoritative.
