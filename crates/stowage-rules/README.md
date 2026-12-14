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
[[forbid]]
name = "domain-is-the-bottom-layer"
from = "orders-domain"
to = { workspace = true }
reason = "Every other crate builds on the domain."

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
  reason: Every other crate builds on the domain.

error[domain-is-independent-of-sql]: orders-domain depends on sqlx-core
  orders-domain → db-pool → sqlx-core
  reason: Keeping storage out of the domain means its logic can be tested without a database.

2 violations of 2 rules
```

For a complete workspace, see [`examples/shop`](https://github.com/ThomWright/stowage/tree/main/examples/shop).

## Rules

Each `[[forbid]]` table forbids crates in `from` from depending on crates in `to`:

| Key | Value | Default |
| --- | --- | --- |
| `name` | A unique name for reports: letters, digits, `-` and `_`. | Required |
| `from` | The source crates, [chosen](#choosing-crates) from the workspace members. | Required |
| `to` | The forbidden crates, [chosen](#choosing-crates) from every package. | Required |
| `reach` | `"direct"` for each source's own dependencies, or `"transitive"` for dependencies of dependencies too. | `"direct"` |
| `kinds` | The [path kinds](#path-kinds) forbidden: `"normal"`, `"build"` and `"dev"`. | All three |
| `reason` | Why, shown in the report. | Required |
| `allow` | [Exceptions](#exceptions): dependencies which aren't violations. | None |

The report shows a block for each rule and forbidden crate. A block with several members, or several ways in, shows an example path and lists the members whose own dependencies bring the crate in: removing those dependencies fixes every violation in the block.

## Choosing crates

`from` and `to` each take a crate name, a list of crate names, an inline group or named groups.

A crate name can use `*` to match any run of characters and `?` to match exactly one. Case, and `-` versus `_`, are ignored, as on crates.io. A dependency renamed in `Cargo.toml`, such as `codec = { package = "serde" }`, is matched by its package name, `serde`, not its key, `codec`.

An inline group is a table of conditions, and selects the packages which meet all of them:

- `name`: a crate name, or a list of them.
- `workspace`: `true` for workspace members, `false` for external crates.
- `bin`: `true` for packages with a bin target, `false` for those without.
- `except`: crate names to leave out, even if they meet the other conditions.

A list selects a crate if it matches any name in it, but keys in a table must all match:

```toml
[[forbid]]
name = "nothing-depends-on-entrypoints"
from = { workspace = true }
# Either of these crates.
to = ["orders-api", "orders-worker"]
reason = "Code needed by another crate belongs in a library."

[[forbid]]
name = "only-test-harnesses-depend-on-entrypoints"
from = { workspace = true, except = "*-tests" }
# Workspace members which have a bin target.
to = { workspace = true, bin = true }
reason = "Code needed by another crate belongs in a library."
```

To use the same crates in several rules, name the group in `[groups]`, and refer to it with `{ group = "name" }`, or `{ group = [...] }` for several groups. Reports name the group each forbidden crate is in:

```toml
[groups]
serialisation = { name = ["serde", "serde_*"] }

[[forbid]]
name = "domain-does-not-serialise"
from = "orders-domain"
to = { group = "serialisation" }
reason = "A serialised form is a contract owned by another crate."

[[forbid]]
name = "ids-do-not-serialise"
from = "orders-ids"
to = { group = "serialisation" }
reason = "A serialised form is a contract owned by another crate."
```

## Exceptions

An `allow` entry is an intentional exception to a rule: a dependency of one source crate on one target crate, with a reason. It covers every path from the source to the target, and every version of either crate:

```toml
[[forbid]]
name = "nothing-depends-on-entrypoints"
from = { workspace = true }
to = ["orders-api", "orders-worker"]
reason = "Code needed by another crate belongs in a library."
allow = [
  { from = "orders-tests", to = "orders-api", reason = "The service is tested through its entrypoint." },
]
```

`except` in `from` leaves a crate out of a rule altogether, so the rule checks none of its dependencies. `allow` leaves out only the dependency it names.

Each entry must name a crate checked by the rule in `from`, and a crate forbidden by the rule in `to`. Case, and `-` versus `_`, are ignored, as in groups, but `*` and `?` aren't patterns here. An entry matching no violation fails the test, so an exception can't outlive the dependency it was for.

Mistakes in `stowage.toml` fail the test before any rule is checked, such as a misspelt key, an unknown group, a name in `from` which matches no workspace member, or an `except` which leaves out no member. A named group not used by any rule is a warning, which doesn't fail the test.

## Which dependencies are checked

### Path kinds

| Kind | The path | So the crate |
| --- | --- | --- |
| `normal` | has only normal edges | is linked into the source |
| `build` | has a build edge, and doesn't start with a dev edge | only runs while the source is built |
| `dev` | starts with a dev edge | is only in the source's tests, examples and benches |

A proc macro only runs while the source is built, so the edge into it is a build edge, as for a build dependency: `app → serde_derive → syn` is a build path, and a rule with `kinds = ["normal"]` doesn't forbid `serde_derive` or `syn` there. From a proc macro in the workspace, its own dependencies keep the kinds they're declared with. A dependency's own dev-dependencies are never built, so they're ignored. A crate reached by paths of several kinds is reported with the most serious kind in the rule's `kinds`, in the order above.

For example, this rule allows test-only crates only as dev-dependencies:

```toml
[[forbid]]
name = "test-only-crates-stay-in-tests"
from = { workspace = true }
to = ["insta", "proptest"]
reach = "transitive"
kinds = ["normal", "build"]
reason = "Users shouldn't build test-only crates."
```

### Features

Stowage checks each member as if it were built on its own:

- All of the member's own features are on.
- Its dependencies have only the features turned on by the member, directly or through other crates.
- Dependencies for every platform are included, such as `cfg(windows)` ones, and so are those under a `cfg` which is never true, such as `cfg(any())`.

So a feature turned on by a different member isn't on. For example, if `orders-api` turns on the `sqlx` feature of `shared`, but `orders-domain` doesn't, then `shared`'s optional dependency on `sqlx-core` is checked for `orders-api` only.

That's what `cargo tree -p <member> --all-features -e normal,build,dev --target all` shows, except for dependencies on crates without a lib target, which Cargo ignores. Features are resolved as Cargo's resolver 2 does, so a workspace on resolver 1, such as a virtual workspace without `resolver = "2"`, may see differences.

When a path has a hop to an optional dependency, the report shows the features turning it on, starting from the member. Each crate's features are in brackets, and each arrow means "turns on":

```text
error[domain-is-independent-of-sql]: orders-domain depends on sqlx-core
  orders-domain → db-pool → sqlx-core
  db-pool's optional dependency on sqlx-core is turned on by:
    orders-domain → db-pool[default → postgres] → sqlx-core
  reason: Keeping storage out of the domain means its logic can be tested without a database.
```

Here `orders-domain` uses `db-pool`'s default features, `db-pool`'s `default` feature turns on its `postgres` feature, and `postgres` turns on the optional dependency on `sqlx-core`. A chain starting at one of the member's own features says so, as in `orders-domain[serde] → serde (orders-domain is checked with all of its features on)`.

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

- **Slower clean builds** – about 5 to 10 seconds more on the same laptop, to optimise these crates. Rebuilds after changing your own code don't pay it.
- **Harder debugging inside these crates** – a debugger shows optimised code, with variables optimised out. Your own crates aren't affected.
- **Applies to every use of these crates** – wherever they're used in the workspace, not just in Stowage's test.

`[profile.dev.package."*"]` optimises every dependency instead. It's only slightly faster, but makes clean builds much slower, since it applies to all of the workspace's dependencies.
