# cargo-stowage

Checks a Cargo workspace's dependency rules from the command line.

The rules are in a `stowage.toml` at the workspace root, or in its `.config` directory. [The guide](https://github.com/ThomWright/stowage/blob/main/crates/stowage-rules/docs/guide.md) explains how to write them. To check them from a test instead, use [`stowage-rules`](https://github.com/ThomWright/stowage/tree/main/crates/stowage-rules).

Stowage is in early development and not yet published.

## Usage

Install it from the repository:

```sh
cargo install --locked --git https://github.com/ThomWright/stowage cargo-stowage
```

Then check the workspace containing the current directory:

```sh
cargo stowage check
```

- `--manifest-path <PATH>` checks the workspace containing this `Cargo.toml` instead.
- `--config <PATH>` uses this config, rather than the workspace's own `stowage.toml`. Known violations are read from `stowage-violations.toml` next to it.
- `--color <WHEN>` says when to use colour: `always`, `never`, or `auto`, the default, which uses it if standard error is a terminal supporting it. `auto` also follows environment variables such as `NO_COLOR`.

The report and progress messages are written to standard error. The exit code says how the check went:

| Exit code | Meaning |
| --- | --- |
| 0 | Every rule passed, though there may be warnings. |
| 1 | A rule is broken, or an exception or known violation doesn't match any violation. |
| 2 | The rules weren't checked: the arguments are wrong, or the workspace or its config couldn't be loaded. |

To [adopt a rule](https://github.com/ThomWright/stowage/blob/main/crates/stowage-rules/docs/guide.md#adopting-a-rule) which is already broken, add its violations to `stowage-violations.toml`, next to the config:

```sh
cargo stowage baseline
```

Entries already in the file keep their reasons and comments. To start again, delete the file first.

`--print` prints the violations to standard output instead, without changing the file. The other options are the same as for `check`.
