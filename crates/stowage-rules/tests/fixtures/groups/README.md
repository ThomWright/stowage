# groups

A plain graph for testing how rules choose packages: names, groups, `except`, and the labels of groups in reports.

```text
api ──┬──► domain ──► serde
      └──► storage ──┬──► serde
                     ├──► db-pool ──► sqlx-core
                     └──► sqlx-core
```

`api`, `domain` and `storage` are members, and `serde`, `db-pool` and `sqlx-core` are external packages. Every edge is a normal dependency, no package has features, and none has a bin target, so a rule's result follows from the edges alone.

Tests can rely on every package and edge in the diagram.
