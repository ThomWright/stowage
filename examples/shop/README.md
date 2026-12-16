# Example: shop

A small workspace that checks its dependency rules with Stowage. Its [`stowage.toml`](stowage.toml) holds the rules, and [`shop-tests/tests/stowage.rs`](shop-tests/tests/stowage.rs) checks them with one test.

```text
shop-cli ──┬──► shop-repository ──┬──► shop-domain ──► thiserror
[bin, lib] │                      ├──► serde
           │                      ├──► serde_json
           │                      └──► thiserror
           └──► thiserror

shop-tests ──┬──► shop-cli (dev)
             └──► stowage-rules (dev)
```

- `shop-domain` holds the business rules. It depends on no other member, and on no serialisation package, directly or through other packages.
- `shop-repository` owns the JSON form of an order, so the domain types don't need `serde`.
- `shop-cli` is the entrypoint. Its lib runs the CLI on any input and output, so tests can run it without a subprocess.
- `shop-tests` tests the workspace as a whole: the CLI, through its lib, and the Stowage check. It's the only package allowed to depend on the entrypoint, and nothing depends on it. Each other package's behaviour is tested in that package.

Run the check, with the workspace's other tests:

```sh
cargo test
```

To see a violation, add `serde_json.workspace = true` to `shop-domain`'s dependencies and run it again:

```text
error[domain-does-not-serialise]: shop-domain depends on serde_json (serialisation)
  shop-domain → serde_json
  reason: A serialised form is a contract, owned by the package that stores or sends it.

1 violation of 1 rule
```
