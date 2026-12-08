# Resource matching is a minimal normative grammar

Claims are matched by a deliberately small grammar: repository-relative POSIX paths, `..` rejected, policy-defined case sensitivity, symlinks not followed, `*` within one path segment, `?` one character, `**` zero or more segments, with no braces or character classes; symbol, module, interface, and custom resources are exact opaque namespaced strings. Gitignore semantics, brace expansion, case folding, and language-aware symbol resolution were rejected for v1 because independent implementations must agree byte-for-byte, and those features differ across platforms and ecosystems.

Consequences:

- The matching rules and their test vectors are part of the conformance suite.
- Language-aware symbol matching can only arrive with an explicit protocol version bump.
