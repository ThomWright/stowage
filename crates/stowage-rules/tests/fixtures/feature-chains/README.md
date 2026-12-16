# feature-chains

Optional dependencies turned on by chains of features. `app` is the only member, and each line of the diagram below is one case:

```text
app ──► chain[default → fast → simd] ┄┄► simd-impl
app ──► outer[tls] ──► inner[tls] ┄┄► tls-impl
app ──► log-shim ──► common ┄┄► common-extra
app ──► metrics ──► common[extra]
app ──► renamer[default → json] ┄┄► json-impl[fast] ┄┄► json-fast
app ──► compress[zstd] ┄┄► zstd[fast] ┄┄► zstd-asm
        compress[default → fast]
app ──► two-ways[a] ┄┄► two-ways-impl
app ──(build)──► two-ways[b] ┄┄► two-ways-impl
app ──(dev)──► testkit[mock] ┄┄► mock-impl
app ──► mixed ──► mixed-impl

──►      dependency
┄┄►      optional dependency
[a → b]  features turned on, in order
```

- **A chain of named features.** `chain`'s default feature turns on `fast`, which turns on `simd`, which turns on `simd-impl`.
- **A feature of another package.** `outer`'s `tls` feature is `inner/tls`, which turns on `tls-impl`.
- **A feature turned on by a package off the path.** The shortest path to `common-extra` is through `log-shim`, but `metrics` turns on `common`'s `extra` feature. `log-shim`'s dev-dependency on `common` turns `extra` on too, but a dependency's dev-dependencies are never built.
- **A renamed dependency, turning on a feature.** `renamer` depends on `json-impl` as `fast-json`, with `json-impl`'s `fast` feature, which turns on `json-fast`. So the chain to `json-fast` goes through `renamer`'s `dep:fast-json` feature, which the report leaves out.
- **A weak feature.** `compress`'s `fast` feature is `zstd?/fast`, which turns on `zstd`'s `fast` feature only if `zstd` is on already. `app` turns on `zstd` with `compress`'s `zstd` feature.
- **Features on the target and the host.** `app` turns on `two-ways`'s `a` feature as a normal dependency, and its `b` feature as a build dependency. Either turns on `two-ways-impl`, but only `a` is on the target, and only `b` on the host.
- **The member's own dev-dependency.** `app` turns on `testkit`'s `mock` feature, which turns on `mock-impl`.
- **A dependency both optional and required.** `mixed` declares `mixed-impl` as optional, and as required on Unix, so it isn't optional.
