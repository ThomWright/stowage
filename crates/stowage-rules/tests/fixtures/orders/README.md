# orders

A small service with a domain, adapters, entrypoints and a test harness, which follows the five rules in its `stowage.toml`. It's also a realistic graph for testing how rules and reports behave: tests can rely on every package and edge in the diagram below.

```text
orders-tests ──► orders-api ──┬──► orders-domain
                  [bin]       ├──► orders-db ──┬──► orders-domain
                              │                ├──► db-pool ──► sqlx-core
                              │                └──► serde
                              ├──► orders-ids
                              └──► async-graphql

orders-worker ──┬──► orders-domain
    [bin]       └──► orders-db
```

- `orders-domain` depends on nothing, so it is the bottom layer.
- Only the test harness, `orders-tests`, depends on an entrypoint. It depends on nothing else, so it tests the service through its API.
- Nothing depends on the test harness.
- Serialisation (`serde`) and SQL (`sqlx-core`, through `db-pool`) are reached only through `orders-db`. So the domain doesn't depend on any infrastructure, directly or through other packages, or on a serialisation package directly.

`orders-api` and `orders-worker` have a lib target as well as a bin, because Cargo ignores a dependency on a package with no lib target.

The rules are in [`stowage.toml`](stowage.toml).
