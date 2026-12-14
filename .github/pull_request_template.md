## What and why

<!-- One or two sentences. Link the issue: Closes #123 -->

## Checks

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `cargo test --workspace --all-features`
- [ ] `nix flake check` (new files are `git add`ed first)
- [ ] No real hostnames, addresses, context names, URLs or credentials in code, docs, fixtures or logs
- [ ] Docs and `CHANGELOG.md` updated when behaviour or the contract changed
