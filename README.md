# Stowage

Declarative dependency rules for Cargo workspaces.

Stowage is in early development and not yet published.

> [!NOTE]
> This project is heavily vibe coded.

## Usage

- [`crates/stowage-rules`](crates/stowage-rules/README.md) shows how to get started, checking rules from a test.
- [`crates/cargo-stowage`](crates/cargo-stowage/README.md) is a command-line tool which checks the same rules, with `cargo stowage check`.
- [The guide](crates/stowage-rules/docs/guide.md) explains how to write rules.
- [The glossary](crates/stowage-rules/docs/glossary.md) defines Stowage's terms, and marks those which share a name with a Cargo term but mean something else.
- [`examples/shop`](examples/shop/README.md) is a small example workspace.

Stowage checks its own dependencies too, with the rules in [`stowage.toml`](stowage.toml).

## Development

Run the tests as CI does:

```sh
cargo test --workspace --locked
```

They need no network access: the tests load small fixture workspaces, described in [`crates/stowage-rules/tests/fixtures`](crates/stowage-rules/tests/fixtures/README.md).

CI also checks the example workspace, which is separate from Stowage's:

```sh
cargo test --workspace --locked --manifest-path examples/shop/Cargo.toml
```

The example builds `stowage-rules` from this repository, but has its own `Cargo.lock`. After changing `stowage-rules`' dependencies, run that command once without `--locked`, and commit the example's updated lockfile.

The search for dependency paths has [proptest](https://proptest-rs.github.io/proptest/) property tests. When one fails, proptest saves the failing case under `proptest-regressions/` and replays it on every later run, so commit that file with the fix. Set `PROPTEST_CASES` (default 256) to run more cases.

Messages shown to users, such as config errors, are checked with [insta](https://insta.rs) inline snapshots, so a change to their wording shows up as a diff in review. They aren't a contract: improve them freely, and accept the new snapshots with `cargo insta review`, from [cargo-insta](https://insta.rs/docs/cli/).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
