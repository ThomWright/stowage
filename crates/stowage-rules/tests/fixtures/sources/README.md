# sources

Two packages with the same name and version, `twin 1.0.0`, from different sources, so reports have to tell them apart.

```text
app ──┬──► twin 1.0.0 (path: ../external/twin)
      └──► twin 1.0.0 (crates.io)
```

Cargo identifies a package by its name, version and source, so these are two packages, built separately. The crates.io copy comes from [`../registry`](../registry), which stands in for crates.io through this workspace's [`.cargo/config.toml`](.cargo/config.toml).

Cargo only reads `.cargo/config.toml` from the working directory and its parents, not from a `--manifest-path`, so this workspace loads with its own directory as the working directory.
