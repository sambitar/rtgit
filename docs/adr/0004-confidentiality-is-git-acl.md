# Confidentiality is the Git repository's access control

Contracts, claims, and dependencies are plaintext files committed to the repository, so read confidentiality is exactly the Git host's repository access control. End-to-end encryption to a participant keyring was rejected because it would duplicate Git ACLs and drift from them; relay notifications carry only identifiers and commit references.

Consequences:

- Anyone with repository read access can read all coordination state, including history.
- The relay cannot read durable content, but neither can it hide content from Git readers.
- Secrets must never appear in RTGit files.
