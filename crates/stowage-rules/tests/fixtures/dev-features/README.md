# dev-features

Features turned on by dev-dependencies, which Cargo leaves off when it isn't building tests, examples or benches:

```text
app ──► common
app ──(dev)──► common[extra] ┄┄► common-extra

server ──► common
server ──► metrics ──► common[extra] ┄┄► common-extra
server ──(dev)──► common[extra]

──►      dependency
┄┄►      optional dependency
[a]      feature turned on
```

- **A feature turned on only by a dev-dependency.** `app` depends on `common` normally, but only its dev-dependency turns on `extra`. So `common-extra` is only built for `app`'s tests, though the path to it has no dev-dependency.
- **A feature turned on by a dev-dependency and a normal one.** `server`'s dev-dependency on `common` turns on `extra`, but so does `metrics`. So `common-extra` is built for `server` itself, because of `metrics`.
