# Enrollment and revocation are signed registry commits

Adding, changing, or revoking a participant is a signed commit to the registry, and authority is whoever can push or merge that path (branch protection, CODEOWNERS). RTGit verifies signatures and registry contents; the Git host's access control is the deployment-time enforcement of trusted governance.

Consequences:

- Registration is asynchronous and requires push access; a participant without push rights is enrolled by one who has them.
- Revocation takes effect when a participant next fetches; relay notification only shortens that window.
- Revoking host account access is a separate, host-level action the protocol cannot perform.
