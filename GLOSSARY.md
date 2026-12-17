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

  Stowage calls this a package's [origin](#stowage-terms), because a rule's source means something else.

- **Workspace** – packages sharing one `Cargo.lock`, output directory and settings

  Its **members** are the packages in it. Every other package in its graph is external.

- **Dependency kinds** – normal, build and dev

  Normal dependencies are listed in `[dependencies]`, and are linked into the package. Build dependencies, in `[build-dependencies]`, are used by its build script. Dev dependencies, in `[dev-dependencies]`, are used only by its tests, examples and benches.

- **Target** – depends on the context

  Usually one of a package's library, binary, example, test or bench targets, each of which builds a crate. It can also mean the target directory (`target/`), or the platform being built for.

- **Host and target platforms** – the machine running the compiler, and the platform being built for

  Build scripts, proc macros and their dependencies are built for the host. Everything else is built for the target. Cargo's resolver 2 resolves features separately for each, so Stowage does too, but rules never mention platforms.

- **Feature** – a named flag for conditional compilation

  Turning one on can turn on an optional dependency.

## Stowage terms

- **Rule** – a `[[forbid]]` table in `stowage.toml`

  It forbids its sources from depending on its targets.

- **Source** (of a rule) – a workspace member chosen by a rule's `from`

  The rule checks this member's dependencies. Not Cargo's source: Stowage calls that a package's origin.

- **Target** (of a rule) – a package chosen by a rule's `to`

  A source mustn't depend on it. Not a Cargo target, nor the target platform.

- **Origin** – where a package comes from, which Cargo calls its source

  Either a path, relative to the workspace root, or the source exactly as Cargo writes it in `Cargo.lock`. Reports show it only when two packages share a name and version.

- **Group** – a set of packages, chosen by conditions such as `name` and `workspace`

  It's inline in a rule, or named in `[groups]`.

- **Path** – a chain of dependencies from a source to a target

  Not a path dependency, nor a path source.

- **Path kind** – normal, build or dev, worked out from the dependency kinds along a path

  A path starting with a dev dependency is dev. Otherwise, one with a build dependency is build, and the rest are normal.

- **Reach** – how far a rule looks: direct, for a source's own dependencies, or transitive, for theirs too.

- **Violation** – a dependency of a source on a target, forbidden by a rule

  The report shows one example path for each rule and target, of the most serious path kind.

- **Exception** – an `allow` entry in a rule: a dependency of one source on one target, with a reason

  It's meant to stay.

- **Known violation** – an entry in `stowage-violations.toml`

  The violation it names isn't reported. It's debt, to be fixed.
