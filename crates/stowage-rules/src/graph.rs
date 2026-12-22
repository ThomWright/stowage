//! The resolved dependency graph of a Cargo workspace: its packages, and what Cargo builds for
//! each workspace member.

use std::cmp::Ordering;
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use semver::Version;

/// A workspace's packages, and the resolution of each of its members.
#[derive(Debug)]
pub(crate) struct Graph {
    /// Sorted by name, version, then origin.
    packages: Vec<Package>,
    /// One for each workspace member.
    resolutions: Vec<Resolution>,
}

impl Graph {
    /// Creates a graph of `packages` and `resolutions`.
    ///
    /// `packages` must be sorted by name, version, then origin, which is the order of their
    /// [`PackageIndex`]s. `resolutions` must have one resolution for each workspace member, and
    /// refer only to packages in `packages`.
    pub(crate) fn new(packages: Vec<Package>, resolutions: Vec<Resolution>) -> Self {
        Self {
            packages,
            resolutions,
        }
    }

    pub(crate) fn packages(&self) -> &[Package] {
        &self.packages
    }

    pub(crate) fn package(&self, id: PackageIndex) -> &Package {
        &self.packages[id.0]
    }

    pub(crate) fn resolutions(&self) -> &[Resolution] {
        &self.resolutions
    }
}

/// The index of a package in one [`Graph`]'s packages, so ordered as they are: by name, version,
/// then origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PackageIndex(usize);

impl PackageIndex {
    /// Wraps `index`, a position in a graph's packages.
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index)
    }

    /// The index of the package in its graph's packages.
    pub(crate) fn index(self) -> usize {
        self.0
    }
}

/// A package in the graph: a workspace member or an external package.
#[derive(Debug)]
pub(crate) struct Package {
    pub(crate) id: PackageId,
    pub(crate) workspace_member: bool,
    /// Has at least one bin target.
    pub(crate) has_bin: bool,
}

impl Package {
    /// The package's name.
    pub(crate) fn name(&self) -> &str {
        &self.id.name
    }

    /// The package's version.
    pub(crate) fn version(&self) -> &str {
        &self.id.version
    }
}

/// A package's identity, as Cargo defines its package ID: its name, version and origin. No two
/// packages in a graph share one, though they can share a name and version, such as a path package
/// and its crates.io copy.
///
/// Package IDs are ordered by name, then version, then origin, with versions in semver order, so
/// `9.0.0` comes before `10.0.0`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PackageId {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) origin: Origin,
}

impl Ord for PackageId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.name
            .cmp(&other.name)
            .then_with(|| compare_versions(&self.version, &other.version))
            .then_with(|| self.origin.cmp(&other.origin))
    }
}

impl PartialOrd for PackageId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Compares two versions in semver order. Cargo's versions are always semver, but versions which
/// aren't come after those which are, in text order, so the order stays total.
fn compare_versions(a: &str, b: &str) -> Ordering {
    match (Version::parse(a), Version::parse(b)) {
        (Ok(semver_a), Ok(semver_b)) => semver_a.cmp(&semver_b).then_with(|| a.cmp(b)),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

/// Where a package comes from: what Cargo calls its source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Origin {
    /// A directory, relative to the workspace root: a workspace member, or a path dependency
    /// outside the workspace.
    Path(String),
    /// A registry or git repository, as Cargo writes it in `Cargo.lock`, such as
    /// `registry+https://github.com/rust-lang/crates.io-index` or
    /// `git+https://github.com/o/r?rev=abc#abc1234`.
    External(String),
}

impl Origin {
    /// crates.io, as Cargo writes it in `Cargo.lock`.
    pub(crate) const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
}

impl PackageId {
    /// The package's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The package's version.
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Where a package in a resolution is built to run.
///
/// - **Target**: the platform the source is being built to run on. Normal and dev
///   dependencies are compiled for the target and linked into what the source member produces.
/// - **Host**: the machine running the compiler. Build scripts, proc macros, and all of their
///   dependencies are compiled for the host and run there, at build time.
///
/// Cargo resolves features separately for each, so one package can appear on both with
/// different features.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Platform {
    Target,
    Host,
}

/// A package built for a [`Platform`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Node {
    pub(crate) package: PackageIndex,
    pub(crate) platform: Platform,
}

/// The kind of a dependency edge: how the package depending on it uses the dependency. Ordered
/// from closest to furthest from shipped code, like [`PathKind`](crate::PathKind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EdgeKind {
    /// The dependency is linked into the package that depends on it.
    Normal,
    /// The dependency runs at build time: it's a build-dependency, or a proc macro depended on by
    /// a package on the target.
    Build,
    /// The dependency is used only by the source's tests, examples and benches.
    Dev,
}

/// A dependency of one node on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Edge {
    pub(crate) from: Node,
    pub(crate) to: Node,
    pub(crate) kind: EdgeKind,
    /// Only in the source's dev build, as described on [`Resolution`]. Always true for a dev edge.
    pub(crate) dev_only: bool,
}

/// What Cargo builds for one workspace member: the member and its dependencies, direct and
/// transitive, each built for a platform, and the dependency edges between them.
///
/// It covers two builds:
///
/// - The **normal build** is what `cargo build` builds, without the source's dev-dependencies.
/// - The **dev build** is what Cargo builds for the source's tests, examples and benches. It has
///   everything in the normal build, and the dev-dependencies.
///
/// A dev-dependency can turn on a feature of a package which is in both, and that feature can turn
/// on an optional dependency. So a normal or build edge can be only in the dev build too.
#[derive(Debug)]
pub(crate) struct Resolution {
    pub(crate) source: PackageIndex,
    /// The platform the source is built for.
    pub(crate) platform: Platform,
    /// Every node in the dev build, with the named features enabled on it. Not built outside
    /// tests, because copying every feature name of every node, for every workspace member, is a
    /// large part of loading a big workspace.
    #[cfg(test)]
    pub(crate) features: BTreeMap<Node, BTreeSet<String>>,
    /// Every node in the normal build, with the named features enabled on it.
    #[cfg(test)]
    pub(crate) normal_features: BTreeMap<Node, BTreeSet<String>>,
    /// The edges of both builds. No two differ only in [`dev_only`](Edge::dev_only).
    pub(crate) edges: BTreeSet<Edge>,
}
