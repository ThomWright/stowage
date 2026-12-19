# unused-entry

Two members, `app` and `lib`, with no dependencies between them. Its [`stowage.toml`](stowage.toml) forbids depending on `lib`, and has an `allow` entry for `app` depending on it. `app` doesn't, so the entry doesn't match any violation, and checking the workspace fails.
