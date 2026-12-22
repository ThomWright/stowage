# host-dev-deps

Packages built for the host, with a dependency which is only on for their own tests:

```text
app ──► macros ┄┄► common[extra] ┄┄► common-extra
        macros ──(dev)──► common[extra]
app ──(build)──► codegen ┄┄► common[extra] ┄┄► common-extra
                 codegen ──(dev)──► common[extra]
app ──(dev)──► devdep

──►      dependency
┄┄►      optional dependency
[a]      feature turned on
```

`macros` is a proc macro. Nothing depending on `macros` or `codegen` turns on their optional dependency on `common`, and a dependency's dev-dependencies are never built, so Cargo builds `common` only for `macros` and `codegen` themselves. guppy follows their dev-dependencies when they're built for the host, whatever they're built for.

`app` has a dev-dependency of its own so that its dev build differs from its normal one.
