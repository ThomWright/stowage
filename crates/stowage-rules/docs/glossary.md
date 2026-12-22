# Glossary

## Cargo terms

As defined in [the Cargo Book's glossary](https://doc.rust-lang.org/cargo/appendix/glossary.html).

- **Package** – a `Cargo.toml` manifest and the source files it describes

  It has a name and a version.

- **Crate** – a library or a binary, built from one of a package's targets

  A package can hold several crates, such as a library and a binary. Cargo also uses "crate" loosely to mean a package, as crates.io does, but Stowage doesn't.

- **Package ID** – a package's name, version and source

  Uniquely identifies a package. Cargo writes it as a package ID specification, such as `registry+https://github.com/rust-lang/crates.io-index#regex@1.4.3`.

- **Source** – where a package comes from: a registry, a git repository or a path

  Stowage calls this a package's [origin](#stowage-terms), because a rule's source is a workspace member checked by it.

- **Workspace** – packages sharing one `Cargo.lock`, output directory and settings

  Its **members** are the packages in it. Every other package in the dependency graph is external.

- **Dependency kinds** – normal, build and dev

  Normal dependencies are listed in `[dependencies]`, and are linked into the package. Build dependencies, in `[build-dependencies]`, are used by its build script. Dev dependencies, in `[dev-dependencies]`, are used only by its tests, examples and benches.

- **Target** – a package's library, binary, example, test or bench, each built into a crate

  Cargo also says "target" for the target directory (`target/`), and for the platform being built for. A rule's [target](#stowage-terms) is something else.

- **Host and target platforms** – the machine running the compiler, and the platform being built for

  Build scripts, proc macros and their dependencies are built for the host. Everything else is built for the target. Cargo's resolver 2 resolves features separately for each, so Stowage does too, but rules never mention platforms.

- **Feature** – a named flag for conditional compilation

  Turning one on can turn on an optional dependency.

## Stowage terms

- **Rule** – a `[[forbid]]` table in `stowage.toml`: a dependency rule or a package rule

- **Dependency rule** – a rule with `from` and `to`

  It forbids its sources from depending on its targets.

- **Package rule** – a rule with `packages` in place of `from`, `to` and `transitive`

  It forbids the chosen packages from being in the build. A package is in the build if it's a workspace member, or if a workspace member depends on it by a path of one of the rule's path kinds. A workspace member is forbidden only if the rule checks normal paths, since `cargo build` builds every workspace member.

- **Source** (of a rule) – a workspace member chosen by a rule's `from`

  The rule checks this workspace member's dependencies. Not Cargo's source: Stowage calls that a package's origin.

- **Target** (of a rule) – a package chosen by a rule's `to`

  A source mustn't depend on it. Not a Cargo target, nor the target platform.

- **Origin** – where a package comes from: Cargo's source

  Either a path relative to the workspace root, such as `crates/twin`, or the source as written in `Cargo.lock`, such as `registry+https://github.com/rust-lang/crates.io-index`. Reports show it only when two packages share a name and version.

- **Group** – a set of packages, chosen by conditions such as `name` and `workspace`

  It's inline in a rule, or named in `[groups]`. A named group with `workspace = true` matches at least one workspace member.

- **Path** – a chain of dependencies from a source to a target

  Not a path dependency, nor a path source.

- **Path kind** – normal, build or dev: how a path's target is built for the source

  A path is dev if it's only built for the source's tests, examples and benches: it starts with a dev dependency, or needs a feature turned on only by one. Any other path with a build dependency is build. The rest are normal.

- **Transitive** – whether a rule checks dependencies of dependencies too, or only a source's own

- **Violation** – a dependency of a source on a target, forbidden by a dependency rule, or a package forbidden by a package rule

  The report shows one example path for each finding, except a forbidden workspace member's. The example is the shortest path of the kind closest to shipped code: normal, then build, then dev.

- **Finding** – the violations of one rule with the same target, or one package forbidden by a package rule

  It's one problem for the user to fix: removing whatever brings the target in fixes every violation in it.

- **Exception** – an `allow` entry in a rule: a dependency of one source on one target, with a reason

  It's meant to stay.

- **Bring in** – to depend on a package directly, or through packages outside the workspace

  Said of a workspace member. One which depends on a package only through other workspace members doesn't bring it in.

- **Known violation** – an entry in `stowage-violations.toml`: a dependency of one source on one target, or one workspace member bringing in one forbidden package

  Its violation isn't reported. It's debt, to be fixed.

- **Entry** – an exception or a known violation

  The API's name for either, as in `UnusedEntry`.
