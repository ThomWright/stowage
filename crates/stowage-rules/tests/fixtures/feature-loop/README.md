# feature-loop

An optional dependency turned on by a chain of features which is part of a dependency cycle through a dev-dependency. `app` is the workspace member being checked:

```text
app[extra] ──► lib[extra] ┄┄► extra-impl
   ▲               │
   │             (dev)
   │               ▼
   └──────── lib-testing
```

- **The cycle.** `lib`'s tests use `lib-testing`, which depends on `app` with its `extra` feature, which turns on `lib`'s `extra` feature, which turns on `extra-impl`.
- **The cycle split by a build.** Building `app` doesn't build `lib`'s dev-dependencies, so `lib-testing` isn't in `app`'s build, and the only path into `app`'s `extra` feature from inside the cycle is missing.
- **A feature outside the cycle.** `app`'s `other` feature turns on nothing, but leads into the cycle through `app` itself. guppy 0.19.1 took that as a way into the whole cycle, so it left out the links between `app[extra]`, `lib[extra]` and `extra-impl` (fixed by guppy-rs/guppy#768).
