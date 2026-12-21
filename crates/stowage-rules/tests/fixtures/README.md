# Test fixtures

Small Cargo workspaces, loaded by tests with real `cargo metadata`. Each directory other than `external/` and `registry/` is a workspace, with its own README describing its scenario.

**A test should rely only on its fixture's scenario,** or on something every fixture has, such as workspace members. If a test needs anything else, give it a fixture of its own, rather than relying on how another fixture happens to be. Otherwise a fixture's README doesn't say what depends on it, and changing it for one test can break another.

- `external/` holds packages that stand in for crates.io packages. Fixtures depend on them by path. They sit outside every fixture workspace, so they load as external packages, not workspace members.
- `registry/` stands in for crates.io itself, as a local directory source, for fixtures which need a package from crates.io rather than a path. Each package has a `.cargo-checksum.json`, which Cargo requires of a directory source; its checksum is zeros, and the lockfile records the same.
- The packages have empty source files. Only their manifests matter.
- **Each workspace's `Cargo.lock` is committed.**

  Unit tests load fixtures with `--locked --offline`, so a stale lockfile fails them. Integration tests load them through `Workspace::load_from`, which rewrites a stale lockfile, so CI fails if the tests leave a lockfile changed. After changing a fixture's manifests, regenerate its lockfile with `cargo generate-lockfile --offline` in its directory.
- The Stowage workspace excludes this directory, so Cargo never treats fixture packages as Stowage's own members.

Most tests write their rules in the test, and check them against a fixture's packages. A workspace's own config, where it has one, is for tests which load it from disk, including `cargo-stowage`'s. It's a `stowage.toml` at the workspace's root or in `.config/`, unless described otherwise:

- `orders`: five rules for a service with a domain, adapters, entrypoints and a test harness, and a workspace which follows them.
- `orders-broken`: the same five rules, and a workspace which breaks each once.
- `dev-cycle`: in `.config/`, one rule, broken twice, with both violations known in its `stowage-violations.toml`, so checking it passes.
- `no-rules`: no rules, so checking it passes with a warning.
- `unused-entry`: an `allow` entry for a dependency which doesn't exist, so checking it fails.
- `invalid-config`: invalid, with three errors.
- `config-elsewhere`: in `rules/layers.toml`, one rule, broken once, with the violation known in the `stowage-violations.toml` next to it, so checking it passes when given that path.
- `no-config`: none, so checking it fails because the config is missing.
- The others have none too, but tests shouldn't rely on that.
