# stowage-rules

Declarative dependency rules for Cargo workspaces.

Workspaces often have rules about which packages may depend on which. Stowage lets you write these rules in a `stowage.toml` at the workspace root, and check them from a test.

Stowage is in early development and not yet published.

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
transitive = true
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

To go further:

- The [guide] explains how to write rules, allow exceptions to them, and adopt one which is already broken.
- The [glossary] defines Stowage's terms, and marks those which share a name with a Cargo term but mean something else.
- [`examples/shop`](https://github.com/ThomWright/stowage/tree/main/examples/shop) is a small example workspace.

## Large workspaces

Loading a workspace takes longer the more workspace members it has. Tests build in the dev profile, which doesn't optimise, and loading is several times slower there than in release. For example, measured on a laptop with 2 cores, a workspace with 566 workspace members loaded in 10 seconds.

To speed it up, optimise Stowage, the [guppy](https://crates.io/crates/guppy) graph library it uses to resolve each workspace member, and `ahash`, the hash function guppy uses, in the workspace's root `Cargo.toml`:

```toml
[profile.dev.package.stowage-rules]
opt-level = 3
[profile.dev.package.guppy]
opt-level = 3
[profile.dev.package.ahash]
opt-level = 3
```

That brings the workspace with 566 workspace members down to 3 seconds, close to a release build. The costs:

- **Slower clean builds** – about 5 to 10 seconds more on the same laptop, to optimise these packages. Rebuilds after changing your own code don't pay it.
- **Harder debugging inside these packages** – a debugger shows optimised code, with variables optimised out. Your own packages aren't affected.
- **Applies to every use of these packages** – wherever they're used in the workspace, not just in Stowage's test.

`[profile.dev.package."*"]` optimises every dependency instead. It's only slightly faster, but makes clean builds much slower, since it applies to all of the workspace's dependencies.

[guide]: docs/guide.md
[glossary]: docs/glossary.md
