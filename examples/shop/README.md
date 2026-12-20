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

`[bin, lib]` marks a package with a binary and a library, and `(dev)` a dev-dependency.

- `shop-domain` holds the business rules. It doesn't depend on another member, or on a serialisation package, directly or through other packages.
- `shop-repository` owns the JSON form of an order, so the domain types don't need `serde`.
- `shop-cli` is the entrypoint. Its library runs the CLI on any input and output, so tests can run it without a subprocess.
- `shop-tests` tests the workspace as a whole: the CLI, through its library, and the Stowage check. It's the only package allowed to depend on the entrypoint, and nothing depends on it. Every other package tests its own behaviour.

The rules also keep OpenSSL out of the build, directly or through other packages, in favour of rustls.

Run the check along with the workspace's other tests:

```sh
cargo test
```

To see a violation, add `serde_json.workspace = true` to `shop-domain`'s dependencies and run `cargo test` again:

```text
error[domain-does-not-serialise]: shop-domain depends on serde_json (serialisation)
  shop-domain → serde_json
  reason: A serialised form is a contract, owned by the package that stores or sends it.

1 violation of 1 rule
```
