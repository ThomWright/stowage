# kinds

How each kind of dependency edge is resolved, from two members: `app`, and the proc macro `macros`.

```text
app ──────────────────► helper ┄┄(dev)┄┄► helper-dev
 ├────────────────────► pm (proc macro) ──► pmdep
 ├──(build)───────────► bdep
 ├──(dev)─────────────► devdep
 ├──(dev)─────────────► devpm (proc macro) ──► pmdep
 └──cfg(windows)──────► winonly

macros (proc macro) ──► helper
 ├────────────────────► pm (proc macro) ──► pmdep
 ├────────────────────► outer[tls] ──► inner[tls] ──► tls-impl
 ├──(build)───────────► bdep
 └──(dev)─────────────► devdep
```

It covers these cases:

- **A dependency's dev-dependencies are never built.** `helper-dev` is not part of `app`'s resolution.
- **A proc macro runs on the host, at build time.** `pm` and all of its dependencies are built for the host, and the edge into it is a build edge. The edges after it keep the kinds they're declared with, so `pm → pmdep` is a normal edge.
- **A proc macro dev-dependency stays a dev edge.** `devpm` is only in `app`'s tests, so `app → devpm` is a dev edge, not a build edge.
- **A proc macro member is built for the host.** Its own dependencies keep the kinds they're declared with, and its optional `tls-impl` is turned on by its own dependency on `outer` with `tls`.
- **Build and dev dependencies of the source** are kept, with their kinds.
- **Platform-specific dependencies** are checked for every platform, so `winonly` is included.

Its `stowage.toml` has no rules, so checking it passes with a warning.
