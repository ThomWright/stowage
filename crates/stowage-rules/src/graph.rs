//! The resolved dependency graph of a Cargo workspace: its packages, and what Cargo builds for
//! each workspace member.

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// A workspace's packages, and the resolution of each of its members.
#[derive(Debug)]
pub(crate) struct Graph {
    /// Sorted by name, then version.
    packages: Vec<Package>,
    /// One for each workspace member.
    resolutions: Vec<Resolution>,
}

impl Graph {
    /// Creates a graph of `packages` and `resolutions`.
    ///
    /// `packages` must be sorted by name, then version, which is the order of their
    /// [`PackageId`]s. `resolutions` must have one resolution for each workspace member, and refer
    /// only to packages in `packages`.
    pub(crate) fn new(packages: Vec<Package>, resolutions: Vec<Resolution>) -> Self {
        Self {
            packages,
            resolutions,
        }
    }

    pub(crate) fn packages(&self) -> &[Package] {
        &self.packages
    }

    pub(crate) fn package(&self, id: PackageId) -> &Package {
        &self.packages[id.0]
    }

    pub(crate) fn resolutions(&self) -> &[Resolution] {
        &self.resolutions
    }
}

/// Identifies a package within one [`Graph`]. Ordered as the graph's packages are: by name, then
/// version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PackageId(usize);

impl PackageId {
    /// Returns the ID of the package at `index` in a graph's packages.
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index)
    }

    /// The index of the package in its graph's packages.
    pub(crate) fn index(self) -> usize {
        self.0
    }
}

/// A package in the graph: a workspace member or an external crate.
#[derive(Debug)]
pub(crate) struct Package {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) workspace_member: bool,
    /// Has at least one bin target.
    pub(crate) has_bin: bool,
}

/// Where a package in a resolution is built to run.
///
/// - **Target**: the platform the source member is being built to run on. Normal and dev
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
    pub(crate) package: PackageId,
    pub(crate) platform: Platform,
}

/// The kind of a dependency edge: how the package depending on it uses the dependency. Ordered
/// from most to least serious, like [`PathKind`](crate::PathKind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EdgeKind {
    /// The dependency is linked into the package that depends on it.
    Normal,
    /// The dependency runs at build time: it's a build-dependency, or a proc macro depended on by
    /// a package on the target.
    Build,
    /// The dependency is used only by the source member's tests, examples and benches.
    Dev,
}

/// A dependency of one node on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Edge {
    pub(crate) from: Node,
    pub(crate) to: Node,
    pub(crate) kind: EdgeKind,
}

/// What Cargo builds for one workspace member: the member and its dependencies, direct and
/// transitive, each built for a platform, and the dependency edges between them.
#[derive(Debug)]
pub(crate) struct Resolution {
    pub(crate) source: PackageId,
    /// The platform the source member is built for.
    pub(crate) platform: Platform,
    /// Every node in the resolution, with the named features enabled on it. Not built outside
    /// tests, because copying every feature name of every node, for every member, is a large
    /// part of loading a big workspace.
    #[cfg(test)]
    pub(crate) features: BTreeMap<Node, BTreeSet<String>>,
    pub(crate) edges: BTreeSet<Edge>,
}
