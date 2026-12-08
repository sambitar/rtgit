# Authoritative state lives on the default branch

All RTGit state under `.rtgit/` is authoritative only on the repository's default branch; feature branches may carry snapshots but are never coordination truth, and every announcement references the default branch. A dedicated orphan coordination branch was rejected because it adds a second ref every participant must fetch and configure, in exchange for keeping a small number of meaningful state commits out of main history.

Consequences:

- Contract creation and updates need push or merge rights on the default branch; read-only participants contribute through pull requests.
- Branch protection, required reviews, CODEOWNERS, and signed-commit rules apply directly to coordination state.
- Clients resolve contract state at the default branch's head, never at a working branch's head.
