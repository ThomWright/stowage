# Writing rules

Stowage reads its rules from `stowage.toml`, next to the workspace's root `Cargo.toml` or in its `.config` directory. A mistake in the file, such as a misspelt key or an unknown group, is an error, and Stowage doesn't check any rules until it's fixed.

The [glossary] defines the terms used here.

## Rules

Each `[[forbid]]` table is a rule. There are two kinds, for two different questions:

- **Who may depend on this package?** Use a [dependency rule](#dependency-rules), with `from` and `to`. For example, the domain can't depend on a SQL client, but other packages can.
- **Should this package be in the build at all?** Use a [package rule](#package-rules), with `packages`. For example, nothing should bring in `openssl-sys`, even through another package.

### Dependency rules

A dependency rule forbids packages in `from` from depending on packages in `to`:

| Key | Meaning | Default |
| --- | --- | --- |
| `name` | A unique name for reports: letters, digits, `-` and `_`. | Required |
| `from` | The rule's sources: the workspace members whose dependencies are checked. | Required |
| `to` | The rule's targets: the forbidden packages. | Required |
| `transitive` | `false` for each source's own dependencies, or `true` for dependencies of dependencies too. | `false` |
| `kinds` | The [path kinds](#path-kinds) to check: `"normal"`, `"build"` and `"dev"`. | All three |
| `reason` | Why, shown in the report. | Required |
| `allow` | [Exceptions](#exceptions): permitted dependencies, each with a reason. | None |

`from` and `to` take package names or groups, as described in [Choosing packages](#choosing-packages).

For example, this rule keeps SQL clients out of the domain, whether it depends on them directly or through other packages:

```toml
[[forbid]]
name = "domain-is-independent-of-sql"
from = "orders-domain"
to = ["sqlx-core", "tokio-postgres"]
transitive = true
reason = "Keeping storage out of the domain means its logic can be tested without a database."
```

A rule checks dev-dependencies too, unless `kinds` leaves them out. For example, this rule lets the domain's tests use `serde_json`, but not the domain itself:

```toml
[[forbid]]
name = "domain-does-not-write-json"
from = "orders-domain"
to = "serde_json"
kinds = ["normal", "build"]
reason = "The JSON form of an order is a contract owned by another package."
```

### Package rules

A package rule forbids packages anywhere in the build. It has `packages` in place of `from`, `to` and `transitive`:

| Key | Meaning | Default |
| --- | --- | --- |
| `name` | A unique name for reports: letters, digits, `-` and `_`. | Required |
| `packages` | The forbidden packages. | Required |
| `kinds` | The [path kinds](#path-kinds) to check: `"normal"`, `"build"` and `"dev"`. | All three |
| `reason` | Why, shown in the report. | Required |

`packages` takes package names or groups, as for `from` and `to`.

A package is a violation if a workspace member depends on it, directly or transitively, by a path of a kind in `kinds`. For example, this rule forbids async runtimes from the production build, but allows them in tests:

```toml
[[forbid]]
name = "no-async-runtime"
packages = ["tokio", "async-std"]
kinds = ["normal", "build"]
reason = "Checking a dependency graph needs no async runtime."
```

A workspace member is a violation too, if `kinds` includes `"normal"`, even when nothing depends on it, since `cargo build` builds every workspace member. For example, if each layer of the workspace is a named group, this rule checks that every workspace member is in one:

```toml
[groups]
entrypoints = { name = ["orders-api", "orders-worker"] }
adapters = { name = "orders-db" }
domain = { name = ["orders-domain", "orders-ids"] }
layers = { group = ["entrypoints", "adapters", "domain"] }

[[forbid]]
name = "every-member-is-in-a-layer"
packages = { workspace = true, except = { group = "layers" } }
reason = "The layering rules only check workspace members in a layer."
```

The group is inline because it's empty when every workspace member is in a layer, and a named group with `workspace = true` can't be empty, as described in [Choosing packages](#choosing-packages).

Package rules have no [exceptions](#exceptions) yet.

## Choosing packages

`packages`, `from` and `to` each take a package name, a list of package names, or an inline group, which can refer to named groups.

A package name can use `*` to match any sequence of characters, including none, and `?` to match exactly one. Case, and `-` versus `_`, are ignored, as on crates.io.

An inline group is a table of conditions, and selects the packages which meet all of them:

- `name`: a package name, or a list of them.
- `version`: a version requirement, as in `Cargo.toml`, such as `"1.2"` or `"<0.8"`.
- `group`: a named group, or a list of them. The package must be in at least one.
- `workspace`: `true` for workspace members, `false` for external packages.
- `bin`: `true` for packages with a bin target, `false` for those without.
- `except`: packages to leave out, even if they meet the other conditions. It accepts the same values as `packages`, `from` and `to`.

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

To use the same packages in several rules, name the group in `[groups]`, and refer to it with `{ group = "name" }`, or `{ group = [...] }` for several groups:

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

A named group can refer to other groups with `group`, as an inline group can, but groups can't refer to each other in a cycle.

A named group with `workspace = true` must match at least one workspace member, and each name pattern, group and `except` in it must change which workspace members it matches. Otherwise the config fails, since a group of workspace members which matches none most likely has a misspelt or renamed package in it.

A group can contain other groups:

```toml
[groups]
sql = { name = ["sqlx-*", "tokio-postgres"] }
messaging = { name = "lapin" }
infrastructure = { group = ["sql", "messaging"] }

[[forbid]]
name = "domain-is-independent-of-infrastructure"
from = "orders-domain"
to = { group = "infrastructure" }
transitive = true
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

### Choosing versions

`version` chooses some versions of a package. For example, this rule stops one package going back to an old version, while others are still moving off it:

```toml
[[forbid]]
name = "orders-db-stays-on-new-sqlx"
from = "orders-db"
to = { name = "sqlx-core", version = "<0.8" }
reason = "orders-db has moved to sqlx 0.8."
```

With `except`, a rule can forbid every version but one:

```toml
[[forbid]]
name = "one-opentelemetry"
packages = { name = "opentelemetry", except = { version = "0.31" } }
reason = "Each version has its own global state, so mixing them loses traces."
```

Requirements match the same versions as in Cargo. So `"<0.8"` doesn't match a prerelease such as `0.7.0-rc.1`, but forbidding everything except `"0.8"` does forbid it.

[Exceptions](#exceptions) and [known violations](#adopting-a-rule) don't take a version: each covers every version of its packages.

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

An entry which doesn't match any violation fails the check, so an exception can't outlive its dependency.

### Adopting a rule

A new rule may already be broken in many places. To adopt it without fixing them all first, list its violations in `stowage-violations.toml`, next to `stowage.toml`:

```toml
[[violation]]
rule = "domain-is-independent-of-sql"
from = "orders-domain"
to = "sqlx-core"
reason = "Being moved into orders-db."
```

[`cargo stowage baseline`](https://github.com/ThomWright/stowage/tree/main/crates/cargo-stowage) adds an entry for each violation which isn't listed yet.

`reason` is optional here. Known violations aren't reported, but new ones are. Once one is fixed, its entry matches nothing and fails the check, so the list can only shrink.

Known violations are debt, to be fixed. For a dependency which is meant to stay, use `allow` instead.

A known violation of a [package rule](#package-rules) names the package, and a workspace member bringing it in:

```toml
[[violation]]
rule = "no-async-runtime"
package = "tokio"
brought-in-by = "orders-api"
```

A workspace member brings a package in if it depends on it directly, or through packages outside the workspace. Other workspace members can depend on `orders-api` without an entry of their own, but the check fails if another starts bringing `tokio` in.

A workspace member forbidden by a package rule can't be a known violation, because nothing brings it in. Leave it out of the rule with `except` instead.

## Checked dependencies

### Path kinds

| Kind | The path | Where the target ends up |
| --- | --- | --- |
| `normal` | has only normal dependencies | linked into the source |
| `build` | has a build dependency, and isn't `dev` | only run while the source is built, as a proc macro is |
| `dev` | is only built for the source's tests, examples and benches | only in those tests, examples and benches |

A path is `dev` if it starts with a dev-dependency, or if it needs a feature turned on only by a dev-dependency. For example, if `orders-api` depends on `shared`, but only its dev-dependency on `shared` turns on the `sqlx` feature, then `cargo build` leaves `sqlx-core` out. So `orders-api → shared → sqlx-core` is a `dev` path.

For example, this rule keeps test-only packages to dev-dependencies:

```toml
[[forbid]]
name = "test-only-packages-stay-in-tests"
packages = ["insta", "proptest"]
kinds = ["normal", "build"]
reason = "Test-only packages don't belong in what users build."
```

### Features

Stowage checks each workspace member as if it were built on its own, with all of its own features on. So a feature turned on by a different workspace member isn't on. For example, if `orders-api` turns on the `sqlx` feature of `shared`, but `orders-domain` doesn't turn it on, then `shared`'s optional dependency on `sqlx-core` is checked for `orders-api` only.

The closest Cargo command to what Stowage checks for a workspace member is `cargo tree -p <member> --all-features -e normal,build,dev --target all`. For `normal` and `build` paths only, it's the same command with `-e normal,build`.

[glossary]: glossary.md
