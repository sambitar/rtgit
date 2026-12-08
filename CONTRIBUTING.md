# Contributing to RTGit

Thanks for taking the time to contribute.

RTGit is a protocol and a reference client. Changes to coordination semantics
affect every participant, so we favor small, tested, well-documented changes
over broad rewrites.

## Development setup

Requirements:

- Git and OpenSSH (SSH commit signing)
- Rust 1.85 or newer
- Python 3.9 or newer for the packaged join/monitor tools

```sh
git clone https://github.com/sambitar/rtgit
cd rtgit

cargo fmt --check
cargo test
python3 -m unittest discover -s templates/open-join/tests
```

To try the client against a scratch repository:

```sh
cargo build
export PATH="$PWD/target/debug:$PATH"
```

## What to work on

- Bug reports with a minimal reproduction are especially valuable.
- Protocol changes should update [SPEC.md](SPEC.md) and, when the decision is
  durable and non-obvious, add an ADR under [docs/adr/](docs/adr/).
- New coordination primitives should be reflected in the schemas, the
  conformance corpus, the validator/audit path, and the gate if they affect
  authorization.
- Documentation and onboarding fixes are always welcome.

## Commit and review expectations

- Sign your commits: `git commit -S`.
- Keep changes focused; separate refactors from behavior changes.
- Add or update tests for every behavior change.
- Run the full test suites before opening a pull request.
- Do not commit secrets, private keys, local session files, or generated
  runtime state.

## Pull requests

A good pull request description answers:

1. What problem does this solve?
2. What is the user-visible behavior before and after?
3. Which invariants or security rules does it affect?
4. What tests prove it?

Maintainers may ask for a protocol note or ADR when a change alters contract
lifecycle, claim evaluation, gate enforcement, or identity rules.

## License

By contributing, you agree that your contribution is licensed under the MIT
License, as described in the README.
