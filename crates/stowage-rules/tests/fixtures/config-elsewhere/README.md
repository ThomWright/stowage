# config-elsewhere

Two workspace members, `app` and `lib`, where `app` depends on `lib`. There's no `stowage.toml` at the root or in `.config/`. Instead, [`rules/layers.toml`](rules/layers.toml) forbids depending on `lib`, and `stowage-violations.toml` next to it lists `app`'s dependency as known. Checking the workspace against that config passes only if both files are read.
