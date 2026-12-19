# orders-broken

The `orders` workspace with one deliberate violation of each of the five `orders` rules (see [`orders`](../orders/README.md)). Everything else is the same as `orders`.

| Rule | Violation |
| --- | --- |
| `domain-is-the-bottom-layer` | `orders-domain ──► orders-ids` |
| `only-test-harnesses-depend-on-entrypoints` | `orders-api ──► orders-worker` |
| `nothing-depends-on-test-harnesses` | `orders-worker ──(dev)──► orders-tests` |
| `domain-is-independent-of-infrastructure` | `orders-domain ──► db-pool ──► sqlx-core` |
| `domain-does-not-serialise` | `orders-domain ┄┄[serde]┄┄► serde` |

Tests can rely on these five violations, for example to test `allow` entries and reports.

The `serde` dependency is optional, behind `orders-domain`'s own `serde` feature, which nothing turns on. It's still checked, because Stowage turns on all of `orders-domain`'s own features when checking it.

The rules are in [`stowage.toml`](stowage.toml), the same as in `orders`.
