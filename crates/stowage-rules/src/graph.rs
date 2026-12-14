//! The resolved dependency graph of a Cargo workspace.
//!
//! This is the only module that uses guppy, so that a change to guppy's API, or a switch to
//! another graph library, stays here.

#![expect(
    clippy::disallowed_types,
    reason = "this module is the boundary that keeps guppy out of the rest of the crate"
)]

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod fixtures;

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use guppy::graph::cargo::{BuildPlatform, CargoOptions, CargoResolverVersion, CargoSet};
use guppy::graph::feature::{FeatureEdge, FeatureId, FeatureLabel, FeatureSet, StandardFeatures};
use guppy::graph::{
    BuildTargetId, DependencyDirection, DependencyReq, PackageGraph, PackageLink, PackageMetadata,
};
use guppy::platform::PlatformSpec;
use guppy::{DependencyKind, MetadataCommand};

/// The dependency graph of a Cargo workspace, resolved separately for each workspace member.
///
/// A member's resolution is what Cargo would build for that member on its own, with all of its
/// own features on, including its dev-dependencies, on every platform. Its dependencies get only
/// the features requested by the member, directly or transitively, so a feature turned on only
/// by another member is off. This is what
/// `cargo tree -p <member> --all-features -e normal,build,dev --target all` shows, except that
/// a dependency on a crate with no lib target is left out, as Cargo ignores it when building.
///
/// Features are resolved as Cargo's resolver 2 does, so a workspace on resolver 1, such as a
/// virtual workspace without `resolver = "2"`, may see differences.
#[derive(Debug)]
pub struct Graph {
    /// The directory holding the workspace's root `Cargo.toml`.
    workspace_root: PathBuf,
    /// Sorted by name, then version.
    packages: Vec<Package>,
    /// One for each workspace member.
    resolutions: Vec<Resolution>,
    /// guppy's graph, for resolving a member's features again when they're needed.
    guppy: PackageGraph,
    /// The guppy ID of each package, in the order of `packages`.
    guppy_ids: Vec<guppy::PackageId>,
    /// The package with each guppy ID.
    ids: HashMap<guppy::PackageId, PackageId>,
}

/// Identifies a package within one [`Graph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PackageId(usize);

#[cfg(test)]
impl PackageId {
    /// The package at `index` in a graph's packages, for building resolutions by hand in tests.
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index)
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

/// What one workspace member builds, as described on [`Graph`].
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

/// The features turning on an optional dependency in a member's resolution: a chain of features,
/// each turned on by the one before it, from the member to the optional dependency.
///
/// The chain starts at one of the member's own features, all of which are on, or at the member
/// itself, where one of its dependency declarations turns on features of the dependency, including
/// its default features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureChain {
    /// Each package on the chain in order, starting with the member and ending with the package
    /// depending on the optional dependency, with its named features on the chain, in order. A
    /// package on the chain only because it depends on the next has none.
    ///
    /// Features turning on an optional dependency, such as `dep:serde`, are left out: each is
    /// followed by the dependency it turns on, as the next package or as the optional dependency.
    pub(crate) packages: Vec<(PackageId, Vec<String>)>,
}

/// A feature of a package built for a platform.
type FeatureNode<'g> = (FeatureId<'g>, Platform);

/// The features in one member's resolution, to find the chains of features turning on its optional
/// dependencies.
pub(crate) struct MemberFeatures<'g> {
    graph: &'g Graph,
    member: &'g guppy::PackageId,
    /// The platform the member is built for.
    platform: Platform,
    /// Each feature with the features which turn it on, as described on [`turned_on_by`].
    turned_on_by: HashMap<FeatureNode<'g>, Vec<FeatureNode<'g>>>,
}

/// The workspace's dependency graph couldn't be loaded, for example because `cargo metadata`
/// failed.
#[derive(Debug, thiserror::Error)]
#[error("failed to load the workspace's dependency graph")]
pub struct LoadError(#[source] guppy::Error);

impl Graph {
    /// Loads the graph of the workspace containing `manifest_path` (a `Cargo.toml`), by running
    /// `cargo metadata`.
    ///
    /// # Errors
    ///
    /// Returns an error if `cargo metadata` fails, or its output can't be resolved.
    pub fn load_from(manifest_path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let mut command = MetadataCommand::new();
        command.manifest_path(manifest_path.as_ref());
        Self::from_command(command)
    }

    /// Loads the graph of the workspace containing the current directory, by running
    /// `cargo metadata` in it.
    pub(crate) fn load_current_dir() -> Result<Self, LoadError> {
        Self::from_command(MetadataCommand::new())
    }

    fn from_command(mut command: MetadataCommand) -> Result<Self, LoadError> {
        let graph = PackageGraph::from_command(&mut command).map_err(LoadError)?;
        Self::from_package_graph(graph).map_err(LoadError)
    }

    fn from_package_graph(graph: PackageGraph) -> Result<Self, guppy::Error> {
        let mut metadata: Vec<PackageMetadata<'_>> = graph.packages().collect();
        // Sorted so that package order doesn't depend on guppy's internals.
        metadata.sort_by(|a, b| (a.name(), a.version()).cmp(&(b.name(), b.version())));
        let guppy_ids: Vec<guppy::PackageId> = metadata
            .iter()
            .map(|package| package.id().clone())
            .collect();
        let ids: HashMap<guppy::PackageId, PackageId> = guppy_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), PackageId(index)))
            .collect();
        let packages = metadata.iter().map(Package::new).collect();

        let members: Vec<PackageMetadata<'_>> = graph.workspace().iter().collect();
        let resolutions = resolve_all(&graph, &members, &ids, &cargo_options())?;

        Ok(Self {
            workspace_root: graph.workspace().root().as_std_path().to_owned(),
            packages,
            resolutions,
            guppy: graph,
            guppy_ids,
            ids,
        })
    }

    pub(crate) fn workspace_root(&self) -> &Path {
        &self.workspace_root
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

    /// Whether the dependency of `edge` is optional, as described on [`is_optional`].
    pub(crate) fn is_optional(&self, edge: Edge) -> bool {
        self.optional_link(edge).is_some()
    }

    /// The link of `edge`, if its dependency is optional, as described on
    /// [`is_optional`](Self::is_optional).
    fn optional_link(&self, edge: Edge) -> Option<PackageLink<'_>> {
        let from = &self.guppy_ids[edge.from.package.0];
        let to = &self.guppy_ids[edge.to.package.0];
        self.guppy
            .metadata(from)
            .ok()?
            .direct_links()
            .find(|link| link.to().id() == to && is_optional(link, edge))
    }

    /// The features in the resolution of `member`, which must be a workspace member. `None` if
    /// they can't be resolved, which doesn't happen, as the member was resolved with the same
    /// options when the graph was loaded.
    ///
    /// Features are resolved again for each call, rather than kept from loading, because keeping
    /// every member's features makes loading a big workspace much slower.
    pub(crate) fn member_features(&self, member: PackageId) -> Option<MemberFeatures<'_>> {
        let member = &self.guppy_ids[member.0];
        let metadata = self.guppy.metadata(member).ok()?;
        let cargo_set = CargoSet::new(
            metadata.to_feature_set(StandardFeatures::All),
            self.guppy.feature_graph().resolve_none(),
            &cargo_options(),
        )
        .ok()?;
        Some(MemberFeatures {
            graph: self,
            member,
            platform: member_platform(&metadata),
            turned_on_by: turned_on_by(
                member,
                cargo_set.target_features(),
                cargo_set.host_features(),
            ),
        })
    }
}

impl MemberFeatures<'_> {
    /// The shortest chain of features turning on the dependency of `edge`, if it's
    /// [optional](Graph::is_optional). `edge` must be in the member's resolution. `None` if it
    /// isn't optional, or no chain turns it on, which doesn't happen for an edge in the member's
    /// resolution.
    pub(crate) fn chain(&self, edge: Edge) -> Option<FeatureChain> {
        let link = self.graph.optional_link(edge)?;
        let start = (
            FeatureId::new(
                link.from().id(),
                FeatureLabel::OptionalDependency(link.dep_name()),
            ),
            edge.from.platform,
        );

        // A breadth-first search back from the feature turning the dependency on, to the member.
        let mut next: HashMap<FeatureNode<'_>, FeatureNode<'_>> = HashMap::new();
        let mut queue = VecDeque::from([start]);
        while let Some(node) = queue.pop_front() {
            if self.is_member_root(node) {
                return Some(self.feature_chain(node, &next));
            }
            for &earlier in self.turned_on_by.get(&node).into_iter().flatten() {
                if earlier != start && !next.contains_key(&earlier) {
                    next.insert(earlier, node);
                    queue.push_back(earlier);
                }
            }
        }
        None
    }

    /// Whether a chain can start at `node`: the member itself, or one of its own named features.
    /// Not one of its `dep:` features, as a named feature turns each of those on, and says more.
    fn is_member_root(&self, (feature, platform): FeatureNode<'_>) -> bool {
        feature.package_id() == self.member
            && platform == self.platform
            && !feature.is_optional_dependency()
    }

    /// The chain from `root` to the start of a search, by following `next`.
    fn feature_chain(
        &self,
        root: FeatureNode<'_>,
        next: &HashMap<FeatureNode<'_>, FeatureNode<'_>>,
    ) -> FeatureChain {
        let mut features = vec![root.0];
        let mut node = root;
        while let Some(&later) = next.get(&node) {
            features.push(later.0);
            node = later;
        }
        let mut packages: Vec<(PackageId, Vec<String>)> = Vec::new();
        for feature in features {
            let package = self.graph.ids[feature.package_id()];
            if packages.last().is_none_or(|(last, _)| *last != package) {
                packages.push((package, Vec::new()));
            }
            if let (FeatureLabel::Named(name), Some((_, names))) =
                (feature.label(), packages.last_mut())
            {
                names.push(name.to_owned());
            }
        }
        FeatureChain { packages }
    }
}

impl Package {
    fn new(metadata: &PackageMetadata<'_>) -> Self {
        Self {
            name: metadata.name().to_owned(),
            version: metadata.version().to_string(),
            workspace_member: metadata.in_workspace(),
            has_bin: metadata
                .build_targets()
                .any(|target| matches!(target.id(), BuildTargetId::Binary(_))),
        }
    }
}

impl From<BuildPlatform> for Platform {
    fn from(platform: BuildPlatform) -> Self {
        match platform {
            BuildPlatform::Target => Self::Target,
            BuildPlatform::Host => Self::Host,
        }
    }
}

/// The options for resolving a member as described on [`Graph`].
fn cargo_options() -> CargoOptions<'static> {
    let mut options = CargoOptions::new();
    options
        .set_resolver(CargoResolverVersion::V2)
        .set_include_dev(true)
        // `Any` is the union of all platforms. `Always`, their intersection, would drop every
        // `cfg(...)` dependency.
        .set_host_platform(PlatformSpec::Any)
        .set_target_platform(PlatformSpec::Any);
    options
}

/// Resolves each of `members` in parallel, and returns their resolutions in the order of
/// `members`. If any fail to resolve, returns the error of the earliest of them in `members`.
fn resolve_all(
    graph: &PackageGraph,
    members: &[PackageMetadata<'_>],
    ids: &HashMap<guppy::PackageId, PackageId>,
    options: &CargoOptions<'_>,
) -> Result<Vec<Resolution>, guppy::Error> {
    // Each member's resolution is independent of the others, so they're shared out between
    // threads, one for each available core.
    let threads = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    // Members' dependency trees vary a lot in size, so rather than a fixed share each, every
    // thread takes the next member as it finishes one.
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut resolved = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(member) = members.get(index) else {
                return resolved;
            };
            resolved.push((index, resolve(graph, member, ids, options)));
        }
    };
    let mut resolved = thread::scope(|scope| {
        let handles: Vec<_> = (0..threads).map(|_| scope.spawn(worker)).collect();
        handles
            .into_iter()
            .flat_map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect::<Vec<_>>()
    });
    resolved.sort_unstable_by_key(|(index, _)| *index);
    resolved
        .into_iter()
        .map(|(_, resolution)| resolution)
        .collect()
}

fn resolve(
    graph: &PackageGraph,
    member: &PackageMetadata<'_>,
    ids: &HashMap<guppy::PackageId, PackageId>,
    options: &CargoOptions<'_>,
) -> Result<Resolution, guppy::Error> {
    let initials = member.to_feature_set(StandardFeatures::All);
    let cargo_set = CargoSet::new(initials, graph.feature_graph().resolve_none(), options)?;
    // Every package returned by guppy is one of `graph.packages()`, so it's always in `ids`.
    let node = |package: &PackageMetadata<'_>, platform| Node {
        package: ids[package.id()],
        platform,
    };

    let mut edges = BTreeSet::new();
    let mut add = |link: &PackageLink<'_>, from: Platform, to: Platform, kind: EdgeKind| {
        edges.insert(Edge {
            from: node(&link.from(), from),
            to: node(&link.to(), to),
            kind,
        });
    };
    for link in cargo_set.target_links() {
        add(
            &link,
            Platform::Target,
            Platform::Target,
            normal_or_dev(&link),
        );
    }
    for link in cargo_set.proc_macro_links() {
        let kind = match normal_or_dev(&link) {
            EdgeKind::Dev => EdgeKind::Dev,
            EdgeKind::Normal | EdgeKind::Build => EdgeKind::Build,
        };
        add(&link, Platform::Target, Platform::Host, kind);
    }
    for link in cargo_set.build_dep_links() {
        add(&link, Platform::Target, Platform::Host, EdgeKind::Build);
    }
    for link in cargo_set.host_links() {
        add(&link, Platform::Host, Platform::Host, declared_kind(&link));
    }

    Ok(Resolution {
        source: ids[member.id()],
        platform: member_platform(member),
        #[cfg(test)]
        features: features(&cargo_set, node),
        edges,
    })
}

/// Each feature in a member's resolution with the features which turn it on, from the features on
/// the target and on the host. Each list is sorted, so a search picks the same chain of equally
/// short ones every time. A link from a package to its own base feature is left out, as it turns
/// nothing on.
///
/// A feature on the target turns on one on the host only through a build-dependency, or a
/// dependency on a proc macro.
fn turned_on_by<'g>(
    member: &guppy::PackageId,
    target: &FeatureSet<'g>,
    host: &FeatureSet<'g>,
) -> HashMap<FeatureNode<'g>, Vec<FeatureNode<'g>>> {
    let all = target.union(host);
    let contains = |(feature, platform): FeatureNode<'g>| {
        let set = match platform {
            Platform::Target => target,
            Platform::Host => host,
        };
        // Every feature of a link in `all` is known to guppy, so `contains` succeeds.
        matches!(set.contains(feature), Ok(true))
    };
    // Each feature turning on another, on every platform it could, before keeping only those in
    // the resolution.
    let mut links: Vec<(FeatureNode<'g>, FeatureNode<'g>)> = Vec::new();
    let within_package = |links: &mut Vec<_>, from, to| {
        for platform in [Platform::Target, Platform::Host] {
            links.push(((from, platform), (to, platform)));
        }
    };

    // Only `links` has links between named features of one package, as in `default = ["std"]`.
    // It's hidden from guppy's docs, so guppy is pinned to one version.
    for (from, to, edge) in all.links(DependencyDirection::Forward) {
        if matches!(edge, FeatureEdge::NamedFeature) {
            within_package(&mut links, from, to);
        }
    }
    for link in all.conditional_links(DependencyDirection::Forward) {
        let (from, to) = (link.from(), link.to());
        if from.package_id() == to.package_id() {
            // A feature turning on an optional dependency, as in `json = ["dep:serde_json"]`.
            within_package(&mut links, from.feature_id(), to.feature_id());
            continue;
        }
        let proc_macro = to.package().is_proc_macro();
        let (from, to) = (from.feature_id(), to.feature_id());
        for declared in DECLARED_KINDS {
            // A dependency's dev-dependencies are never built.
            let built = declared != DependencyKind::Development || from.package_id() == member;
            if built && !link.status_for_kind(declared).is_never() {
                for &(from_platform, to_platform, _) in declared_edges(declared, proc_macro) {
                    links.push(((from, from_platform), (to, to_platform)));
                }
            }
        }
    }

    let mut turned_on_by: HashMap<FeatureNode<'g>, Vec<FeatureNode<'g>>> = HashMap::new();
    for (from, to) in links {
        if contains(from) && contains(to) {
            turned_on_by.entry(to).or_default().push(from);
        }
    }
    for earlier in turned_on_by.values_mut() {
        earlier.sort_unstable();
        earlier.dedup();
    }
    turned_on_by
}

/// Whether the dependency of `link` is optional in every declaration giving `edge`, on every
/// platform. A declaration gives `edge` if it gives an edge between the same platforms, and dev
/// only if `edge` is: a package on the host has a single edge for its normal and
/// build-dependencies on a package.
fn is_optional(link: &PackageLink<'_>, edge: Edge) -> bool {
    let proc_macro = link.to().is_proc_macro();
    let gives_edge = |declared| {
        declared_edges(declared, proc_macro)
            .iter()
            .any(|&(from, to, kind)| {
                (from, to) == (edge.from.platform, edge.to.platform)
                    && (kind == EdgeKind::Dev) == (edge.kind == EdgeKind::Dev)
            })
    };
    let mut present = DECLARED_KINDS
        .into_iter()
        .filter(|&declared| gives_edge(declared))
        .map(|declared| link.req_for_kind(declared))
        .filter(DependencyReq::is_present)
        .peekable();
    present.peek().is_some() && present.all(|req| req.status().required_status().is_never())
}

/// Every kind a dependency can be declared with.
const DECLARED_KINDS: [DependencyKind; 3] = [
    DependencyKind::Normal,
    DependencyKind::Build,
    DependencyKind::Development,
];

/// The edges given by a declaration of a dependency on a package, from a package on each platform
/// to the dependency, with their kinds. A proc macro is always on the host, and only runs while
/// the package depending on it is built.
///
/// These are the edges a declaration can give. Which of them are in a member's resolution depends
/// on what's built: for example, a dependency's dev-dependencies are never built.
fn declared_edges(
    declared: DependencyKind,
    proc_macro: bool,
) -> &'static [(Platform, Platform, EdgeKind)] {
    use EdgeKind::{Build, Dev, Normal};
    use Platform::{Host, Target};
    match (declared, proc_macro) {
        (DependencyKind::Normal, false) => &[(Target, Target, Normal), (Host, Host, Normal)],
        (DependencyKind::Normal, true) => &[(Target, Host, Build), (Host, Host, Normal)],
        (DependencyKind::Build, _) => &[(Target, Host, Build), (Host, Host, Build)],
        (DependencyKind::Development, false) => &[(Target, Target, Dev), (Host, Host, Dev)],
        (DependencyKind::Development, true) => &[(Target, Host, Dev), (Host, Host, Dev)],
    }
}

/// The named features enabled on each node of `cargo_set`.
#[cfg(test)]
fn features<'g>(
    cargo_set: &CargoSet<'g>,
    node: impl Fn(&PackageMetadata<'g>, Platform) -> Node,
) -> BTreeMap<Node, BTreeSet<String>> {
    let mut features = BTreeMap::new();
    for (platform, feature_set) in cargo_set.all_features() {
        for list in feature_set.packages_with_features(DependencyDirection::Forward) {
            features.insert(
                node(list.package(), platform.into()),
                list.named_features().map(str::to_owned).collect(),
            );
        }
    }
    features
}

/// The platform a workspace member is built for: the host for a proc macro, as by Cargo, and the
/// target for anything else.
fn member_platform(member: &PackageMetadata<'_>) -> Platform {
    if member.is_proc_macro() {
        Platform::Host
    } else {
        Platform::Target
    }
}

/// The kind of a link followed by `CargoSet` from a package on the host platform, as it's
/// declared. It is dev only when it comes from the source member, because a dependency's
/// dev-dependencies are never built.
fn declared_kind(link: &PackageLink<'_>) -> EdgeKind {
    if link.normal().is_present() {
        EdgeKind::Normal
    } else if link.build().is_present() {
        EdgeKind::Build
    } else {
        EdgeKind::Dev
    }
}

/// The kind of a link followed by `CargoSet` from a package on the target platform. It is dev only
/// when it comes from the source member, because a dependency's dev-dependencies are never built.
fn normal_or_dev(link: &PackageLink<'_>) -> EdgeKind {
    if link.normal().is_present() {
        EdgeKind::Normal
    } else {
        EdgeKind::Dev
    }
}
