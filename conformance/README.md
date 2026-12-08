# Conformance corpus

Fixtures for validating independent implementations of `rtgit/1`.

- `schema/valid` — documents that every conforming JSON Schema validator must accept.
- `schema/invalid` — documents that must be rejected. The file-name prefix selects the schema: `config`, `registry`, `contract`, `project-map`, or `announcement`.
- `derived/matching.json` — path/glob matching, glob intersection, and resource-overlap cases with normative expected results.

Run the corpus:

```sh
cargo test --test conformance
```

Derived-state fixtures (claim conflicts, dependency evaluation) belong here as the corpus grows.
