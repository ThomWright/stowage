# stowage-rules

Declarative dependency rules for Cargo workspaces.

Projects split up into a workspace often have rules about which crates may depend on which. Stowage allows you to define these rules in a `stowage.toml` at the workspace root, and write a test which checks them.

Stowage is in early development and not yet published.

## Getting started

Add Stowage as a dev-dependency of any crate in the workspace:

```toml
[dev-dependencies]
stowage-rules = { git = "https://github.com/ThomWright/stowage" }
```

Write the rules in `stowage.toml`, next to the workspace's root `Cargo.toml`:

```toml
[groups]
domain = { name = "orders-domain", workspace = true }
sql = { name = ["sqlx-core", "tokio-postgres"] }

[[forbid]]
name = "domain-is-the-bottom-layer"
from = "domain"
to = "workspace"
reason = "Every other crate builds on the domain."

[[forbid]]
name = "domain-is-independent-of-sql"
from = "domain"
to = "sql"
reach = "transitive"
reason = "Keeping storage out of the domain means its logic can be tested without a database."
```

Check them from a test, such as `tests/stowage.rs`:

```rust,no_run
#[test]
fn stowage_rules() {
    stowage_rules::assert_workspace();
}
```

The test fails with a report of each broken rule:

```text
error[domain-is-the-bottom-layer]: orders-domain depends on orders-ids (workspace)
  orders-domain → orders-ids
  reason: Every other crate builds on the domain.

error[domain-is-independent-of-sql]: orders-domain depends on sqlx-core (sql)
  orders-domain → db-pool → sqlx-core
  reason: Keeping storage out of the domain means its logic can be tested without a database.

2 violations of 2 rules
```

For a complete workspace, see [`examples/shop`](https://github.com/ThomWright/stowage/tree/main/examples/shop).

## Groups

A group selects the packages which meet all of its conditions:

- `name`: a crate name, or a list of them. `*` matches any run of characters and `?` exactly one. Case, and `-` versus `_`, are ignored, as on crates.io.
- `workspace`: `true` for workspace members, `false` for external crates.
- `bin`: `true` for packages with a bin target, `false` for those without.

```toml
[groups]
serialisation = { name = ["serde", "serde_*"] }
test-harnesses = { name = "*-tests", workspace = true }
```

`workspace` (every member) and `external` (every other package) are built in.

## Rules

Each `[[forbid]]` table forbids crates in `from` from depending on crates in `to`:

| Key | Value | Default |
| --- | --- | --- |
| `name` | A unique name for reports: letters, digits, `-` and `_`. | Required |
| `from` | A group, a list of groups, or `{ not = ... }` for the members in none of them. | Required |
| `to` | A group, or a list of groups. | Required |
| `reach` | `"direct"` for each source's own dependencies, or `"transitive"` for dependencies of dependencies too. | `"direct"` |
| `kinds` | The [path kinds](#path-kinds) forbidden: `"normal"`, `"build"` and `"dev"`. | All three |
| `reason` | Why, shown with every violation. | Required |

```toml
[groups]
entrypoints = { workspace = true, bin = true }
test-harnesses = { name = "*-tests", workspace = true }

[[forbid]]
name = "only-test-harnesses-depend-on-entrypoints"
from = { not = "test-harnesses" }
to = "entrypoints"
reason = "Code needed by another crate belongs in a library."
```

A transitive rule stops at the first forbidden crate on each path, and reports one shortest path to it, of its most serious kind.

Mistakes in `stowage.toml` fail the test before any rule is checked, such as a misspelt key, an unknown group, or a group which should match a member but doesn't (one with `workspace = true`, or used in `from` without `not`).

## Which dependencies are checked

### Path kinds

| Kind | The path | So the crate |
| --- | --- | --- |
| `normal` | has only normal edges | is linked into the source |
| `build` | has a build edge, and doesn't start with a dev edge | only runs while the source is built |
| `dev` | starts with a dev edge | is only in the source's tests, examples and benches |

Every edge out of a build dependency or a proc macro is a build edge. A dependency's own dev-dependencies are never built, so they're ignored. A crate reached by paths of several kinds is reported with the most serious kind in the rule's `kinds`, in the order above.

For example, this rule allows test-only crates only as dev-dependencies:

```toml
[groups]
test-only = { name = ["insta", "proptest"] }

[[forbid]]
name = "test-only-crates-stay-in-tests"
from = "workspace"
to = "test-only"
reach = "transitive"
kinds = ["normal", "build"]
reason = "Users shouldn't build test-only crates."
```

### Features

Stowage checks each member as if it were built on its own:

- All of the member's own features are on.
- Its dependencies have only the features turned on by the member, directly or through other crates.
- Dependencies for every platform are included, such as `cfg(windows)` ones.

So a feature turned on by a different member isn't on. For example, if `orders-api` turns on the `sqlx` feature of `shared`, but `orders-domain` doesn't, then `shared`'s optional dependency on `sqlx-core` is checked for `orders-api` only.

That's what `cargo tree -p <member> --all-features -e normal,build,dev --target all` shows, except for dependencies on crates without a lib target, which Cargo ignores. Features are resolved as Cargo's resolver 2 does, so a workspace on resolver 1, such as a virtual workspace without `resolver = "2"`, may see differences.
