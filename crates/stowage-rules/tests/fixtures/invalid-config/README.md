# invalid-config

One member, `app`, and a [`stowage.toml`](stowage.toml) which is invalid in three ways: a rule name with a space, a reference to a group that isn't defined, and an empty reason. Checking the workspace fails with every error.
