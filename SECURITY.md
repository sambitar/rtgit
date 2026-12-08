# Security policy

RTGit is alpha software. Security reports are taken seriously, especially
issues involving signature verification, claim enforcement, tenant/repository
boundaries, gate bypasses, or join-policy escalation.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x (alpha) | Yes, with best effort |

## Reporting a vulnerability

Please **do not open a public issue** for a suspected vulnerability.

Use GitHub's private vulnerability reporting:

1. Go to the repository's **Security** tab.
2. Choose **Report a vulnerability**.
3. Include a minimal reproduction, affected commit/version, and impact.

If private reporting is unavailable, contact the maintainer through the
GitHub profile listed on the repository.

## Scope

In scope:

- signature or identity bypasses;
- path-claim or contract-authorization bypasses;
- gate bypasses in `pre-receive`, `pre-push`, range, or GitHub Action modes;
- privilege escalation through join policy, registry, or contract transitions;
- relay spoofing that survives signature verification;
- denial of service caused by malformed repository state.

Out of scope:

- the demo relay's availability or rate limits;
- metadata visibility on a deliberately public relay;
- vulnerabilities in Git, OpenSSH, Rust dependencies, or GitHub itself that are
  already reported upstream;
- social engineering.

## Operational guidance

- Treat the relay as public metadata unless you host it privately.
- For production, enforce the gate server-side (pre-receive or CI) in addition
  to client-side hooks.
- Review and revoke `.rtgit/join-policy.json` deliberately.
- Keep signing keys off the repository and out of logs.
