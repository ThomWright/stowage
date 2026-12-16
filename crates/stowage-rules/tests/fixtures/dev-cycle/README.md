# dev-cycle

A package which depends on itself through a dev-dependency: `lib`'s tests use `lib-testing`, a package of test helpers which depends on `lib`.

```text
lib ──(dev)──► lib-testing ──► lib
```

Cargo allows a cycle like this only through a dev-dependency.

Its [`stowage.toml`](.config/stowage.toml), in `.config/` rather than at the root, forbids depending on `lib`, which both packages do. Both violations are listed in [`stowage-violations.toml`](.config/stowage-violations.toml), next to it, so checking it passes.
