# versions

Two versions of the same external package, `codec`, so reports have to tell them apart.

```text
app ──┬──► codec 1.0.0
      └──► codec-compat ──► codec 2.0.0

lib ──┬──► codec 2.0.0
      ├──► codec-compat ──► codec 2.0.0
      └──► codec-utils ───► codec 2.0.0
```

`app` reaches both versions: `codec 1.0.0` directly, and `codec 2.0.0` through `codec-compat`. `lib` reaches `codec 2.0.0` three ways, so a report lists each of them. Every other package has one version.

Its [`stowage.toml`](stowage.toml) has an `allow` entry for a dependency which doesn't exist, so checking the workspace fails.
