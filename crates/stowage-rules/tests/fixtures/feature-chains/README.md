# feature-chains

Optional dependencies turned on by chains of features, for the report to show. `app` is the only member, and each of its dependencies has one case:

```text
app ──► chain[default → fast → simd] ┄┄► simd-impl
app ──► outer[tls] ──► inner[tls] ┄┄► tls-impl
app ──► log-shim ──► common ┄┄► common-extra
app ──► metrics ──► common[extra]
app ──► renamer[default → json] ┄┄► json-impl[fast] ┄┄► json-fast
app ──► compress[zstd] ┄┄► zstd[fast] ┄┄► zstd-asm
        compress[default → fast]

┄┄►  optional dependency
```

- **A chain of named features.** `chain`'s default feature turns on `fast`, which turns on `simd`, which turns on `simd-impl`.
- **A feature of another crate.** `outer`'s `tls` feature is `inner/tls`, which turns on `tls-impl`.
- **A feature turned on by a crate off the path.** The shortest path to `common-extra` is through `log-shim`, but `metrics` turns on `common`'s `extra` feature.
- **A renamed dependency, turning on a feature.** `renamer` depends on `json-impl` as `fast-json`, with its `fast` feature, which turns on `json-fast`. So the chain to `json-fast` goes through `renamer`'s `dep:fast-json` feature, which the report leaves out.
- **A weak feature.** `compress`'s `fast` feature is `zstd?/fast`, which turns on `zstd`'s `fast` feature only if `zstd` is on already. `app` turns on `zstd` with `compress`'s `zstd` feature.
