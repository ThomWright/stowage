# stowage-rules

Declarative dependency rules for Cargo workspaces.

Projects split up into a workspace often have rules about which packages may depend on which. Stowage allows you to define these rules in a `stowage.toml` at the workspace root, and write a test which checks them.

Stowage is in early development and not yet published.

The [glossary](https://github.com/ThomWright/stowage/blob/main/GLOSSARY.md) defines the terms used here, and marks those which share a name with a Cargo term but mean something else.

## Getting started

Add Stowage as a dev-dependency of any workspace member:

```toml
[dev-dependencies]
stowage-rules = { git = "https://github.com/ThomWright/stowage" }
```

Write the rules in `stowage.toml`, next to the workspace's root `Cargo.toml`, or in its `.config` directory:

```toml
[[forbid]]
name = "domain-is-the-bottom-layer"
from = "orders-domain"
to = { workspace = true }
reason = "Every other package builds on the domain."

[[forbid]]
name = "domain-is-independent-of-sql"
from = "orders-domain"
to = ["sqlx-core", "tokio-postgres"]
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
error[domain-is-the-bottom-layer]: orders-domain depends on orders-ids
  orders-domain → orders-ids
  reason: Every other package builds on the domain.

error[domain-is-independent-of-sql]: orders-domain depends on sqlx-core
  orders-domain → db-pool → sqlx-core
  reason: Keeping storage out of the domain means its logic can be tested without a database.

2 violations of 2 rules
```

For a complete workspace, see [`examples/shop`](https://github.com/ThomWright/stowage/tree/main/examples/shop).

## Rules

Each `[[forbid]]` table forbids packages in `from` from depending on packages in `to`:

| Key | Value | Default |
| --- | --- | --- |
| `name` | A unique name for reports: letters, digits, `-` and `_`. | Required |
| `from` | The source packages, [chosen](#choosing-packages) from the workspace members. | Required |
| `to` | The forbidden packages, [chosen](#choosing-packages) from every package. | Required |
| `reach` | `"direct"` for each source's own dependencies, or `"transitive"` for dependencies of dependencies too. | `"direct"` |
| `kinds` | The [path kinds](#path-kinds) forbidden: `"normal"`, `"build"` and `"dev"`. | All three |
| `reason` | Why, shown in the report. | Required |
| `allow` | [Exceptions](#exceptions): dependencies which aren't violations. | None |

The report groups violations by rule and forbidden package. For each, it shows an example path, and lists the members whose own dependencies bring the package in: removing those dependencies fixes every violation in the group.

Mistakes in `stowage.toml`, such as a misspelt key or an unknown group, fail the test before any rule is checked.

## Choosing packages

`from` and `to` each take a package name, a list of package names, an inline group or named groups.

A package name can use `*` to match any run of characters and `?` to match exactly one. Case, and `-` versus `_`, are ignored, as on crates.io.

An inline group is a table of conditions, and selects the packages which meet all of them:

- `name`: a package name, or a list of them.
- `group`: a named group, or a list of them, of which the package is in at least one.
- `workspace`: `true` for workspace members, `false` for external packages.
- `bin`: `true` for packages with a bin target, `false` for those without.
- `except`: packages to leave out, even if they meet the other conditions. It takes anything `from` and `to` take: package names, an inline group or named groups.

A list selects a package if it matches any name in it, but keys in a table must all match:

```toml
[[forbid]]
name = "nothing-depends-on-entrypoints"
from = { workspace = true }
# Either of these packages.
to = ["orders-api", "orders-worker"]
reason = "Code needed by another package belongs in a library."

[[forbid]]
name = "only-test-harnesses-depend-on-entrypoints"
from = { workspace = true, except = "*-tests" }
# Workspace members which have a bin target.
to = { workspace = true, bin = true }
reason = "Code needed by another package belongs in a library."
```

To use the same packages in several rules, name the group in `[groups]`, and refer to it with `{ group = "name" }`, or `{ group = [...] }` for several groups. Reports name the group each forbidden package is in:

```toml
[groups]
serialisation = { name = ["serde", "serde_*"] }

[[forbid]]
name = "domain-does-not-serialise"
from = "orders-domain"
to = { group = "serialisation" }
reason = "A serialised form is a contract owned by another package."

[[forbid]]
name = "ids-do-not-serialise"
from = "orders-ids"
to = { group = "serialisation" }
reason = "A serialised form is a contract owned by another package."
```

A named group can refer to other groups with `group`, as an inline group can, but groups can't refer to each other in a cycle. Reports name each group down to the one with the forbidden package, such as `sqlx-core (infrastructure › sql)`:

```toml
[groups]
sql = { name = ["sqlx-*", "tokio-postgres"] }
messaging = { name = "lapin" }
infrastructure = { group = ["sql", "messaging"] }

[[forbid]]
name = "domain-is-independent-of-infrastructure"
from = "orders-domain"
to = { group = "infrastructure" }
reach = "transitive"
reason = "The domain's logic is tested without infrastructure."
```

With `except`, a rule can forbid everything but a few packages. Here the core may depend on the rest of the core, and on nothing else in the workspace:

```toml
[groups]
core = { name = ["orders-domain", "orders-ids"] }

[[forbid]]
name = "core-is-the-bottom-layer"
from = { group = "core" }
to = { workspace = true, except = { group = "core" } }
reason = "The core's logic is tested on its own."
```

## Exceptions

An `allow` entry is an intentional exception to a rule: a dependency of one source on one target, with a reason. It covers every path from the source to the target, and every version and origin of either package:

```toml
[[forbid]]
name = "nothing-depends-on-entrypoints"
from = { workspace = true }
to = ["orders-api", "orders-worker"]
reason = "Code needed by another package belongs in a library."
allow = [
  { from = "orders-tests", to = "orders-api", reason = "The service is tested through its entrypoint." },
]
```

`except` in `from` leaves a package out of a rule altogether, so the rule checks none of its dependencies. `allow` leaves out only the dependency it names.

An entry matching no violation fails the test, so an exception can't outlive the dependency it was for.

### Adopting a rule

A new rule may already be broken in many places. To adopt it without fixing them all first, list its violations in `stowage-violations.toml`, next to `stowage.toml`:

```toml
[[violation]]
rule = "domain-is-independent-of-sql"
from = "orders-domain"
to = "sqlx-core"
reason = "Being moved into orders-db."
```

Known violations aren't reported, but new ones are. Once one is fixed, its entry matches nothing and fails the test, so the list can only shrink. `reason` is optional.

Known violations are debt, to be fixed. For a dependency which is meant to stay, use `allow` instead.

## Which dependencies are checked

### Path kinds

| Kind | The path | So the package |
| --- | --- | --- |
| `normal` | has only normal edges | is linked into the source |
| `build` | has a build edge, and doesn't start with a dev edge | only runs while the source is built, as a proc macro does |
| `dev` | starts with a dev edge | is only in the source's tests, examples and benches |

For example, this rule allows test-only packages only as dev-dependencies:

```toml
[[forbid]]
name = "test-only-packages-stay-in-tests"
from = { workspace = true }
to = ["insta", "proptest"]
reach = "transitive"
kinds = ["normal", "build"]
reason = "Users shouldn't build test-only packages."
```

### Features

Stowage checks each member as if it were built on its own, with all of its own features on. So a feature turned on by a different member isn't on. For example, if `orders-api` turns on the `sqlx` feature of `shared`, but `orders-domain` doesn't, then `shared`'s optional dependency on `sqlx-core` is checked for `orders-api` only.

When a path has a hop to an optional dependency, the report shows the features turning it on.

The closest Cargo command to what Stowage checks for a member is `cargo tree -p <member> --all-features -e normal,build,dev --target all`.

## Large workspaces

Loading a workspace takes longer the more members it has. Tests build in the dev profile, which doesn't optimise, and loading is several times slower there than in release. For example, measured on a laptop with 2 cores, a workspace with 566 members loaded in 10 seconds.

To speed it up, optimise Stowage, the [guppy](https://crates.io/crates/guppy) graph library it uses to resolve each member, and guppy's hash function, in the workspace's root `Cargo.toml`:

```toml
[profile.dev.package.stowage-rules]
opt-level = 3
[profile.dev.package.guppy]
opt-level = 3
[profile.dev.package.ahash]
opt-level = 3
```

That brings the 566 members down to 3 seconds, close to a release build. The costs:

- **Slower clean builds** – about 5 to 10 seconds more on the same laptop, to optimise these packages. Rebuilds after changing your own code don't pay it.
- **Harder debugging inside these packages** – a debugger shows optimised code, with variables optimised out. Your own packages aren't affected.
- **Applies to every use of these packages** – wherever they're used in the workspace, not just in Stowage's test.

`[profile.dev.package."*"]` optimises every dependency instead. It's only slightly faster, but makes clean builds much slower, since it applies to all of the workspace's dependencies.
