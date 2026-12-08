# Participant identity is a pinned Git signing key

A participant is identified by one or more Git commit-signing keys pinned in the registry: enrollment is a signed commit by an already-authorized participant, proof of possession is an acknowledgment signed with the participant's own key, and rotation is a commit replacing the pinned key. A separate RTGit keypair was rejected because it would duplicate Git's signing and verification without adding authority.

Consequences:

- Any artifact claiming a participant's identity must verify against a key the registry pins to that participant.
- Losing a key means enrolling a replacement through an authorized participant; the old key is removed from the pin.
- Host account access remains outside the protocol's control.
