# orders-broken

The `orders` workspace with one deliberate violation of each of the five `orders` rules (see [`orders`](../orders/README.md)). Everything else is the same as `orders`.

| Rule | Violation |
| --- | --- |
| Domain is the bottom layer | `orders-domain ──► orders-ids` |
| Only test harnesses depend on entrypoints | `orders-api ──► orders-worker` |
| Nothing depends on test harnesses | `orders-worker ┄┄(dev)┄┄► orders-tests` |
| Domain is independent of infrastructure (transitive) | `orders-domain ──► db-pool ──► sqlx-core` |
| Domain does not serialise | `orders-domain ┄┄[serde]┄┄► serde` |

The `serde` dependency is optional, behind `orders-domain`'s own `serde` feature, which nothing turns on. It's still checked, because Stowage turns on all of `orders-domain`'s own features when checking it.

The rules are in [`stowage.toml`](stowage.toml), the same as in `orders`.
