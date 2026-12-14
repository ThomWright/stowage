# dev-cycle

A crate which depends on itself through a dev-dependency: `lib`'s tests use `lib-testing`, a crate of test helpers which depends on `lib`.

```text
lib ┄┄(dev)┄┄► lib-testing ──► lib
```

Cargo allows a cycle like this only through a dev-dependency.
