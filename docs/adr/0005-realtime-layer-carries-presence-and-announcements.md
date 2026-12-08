# The real-time layer carries presence and announcements only

The RT protocol transports signed session presence and announcements that a commit changed state; it never carries uncommitted intentions or claims, and it never decides identity, permission, conflict, or contract state. Pre-commit intent broadcast was rejected because it creates a second, non-durable claim channel that can disagree with Git; committing the proposed contract immediately gives the same awareness with one authority.

Consequences:

- Every coordination fact a participant acts on must be readable from Git.
- The relay can be replaced, restarted, or lost without losing state.
- Conflict and dependency notices are computed locally from Git and are therefore ephemeral.
