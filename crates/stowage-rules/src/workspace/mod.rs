//! Loading a Cargo workspace's [`Graph`] through guppy, and the features turning on its optional
//! dependencies.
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

use crate::graph::{
    Edge, EdgeKind, Graph, Node, Origin, Package, PackageId, PackageIndex, Platform, Resolution,
};
use guppy::graph::cargo::{BuildPlatform, CargoOptions, CargoResolverVersion, CargoSet};
use guppy::graph::feature::{FeatureEdge, FeatureId, FeatureLabel, FeatureSet, StandardFeatures};
use guppy::graph::{
    BuildTargetId, DependencyDirection, DependencyReq, PackageGraph, PackageLink, PackageMetadata,
    PackageSource,
};
use guppy::platform::PlatformSpec;
use guppy::{DependencyKind, MetadataCommand};

/// A Cargo workspace, with its dependency graph resolved separately for each workspace member.
///
/// A member's resolution is what Cargo would build for that member on its own, with all of its
/// own features on, including its dev-dependencies, on every platform. Its dependencies get only
/// the features requested by the member, directly or transitively, so a feature turned on only
/// by another member is off. This is what
/// `cargo tree -p <member> --all-features -e normal,build,dev --target all` shows, except that
/// a dependency on a package with no lib target is left out, as Cargo ignores it when building.
///
/// It's also resolved without its dev-dependencies, as `cargo build` does, since they can turn on
/// features of its other dependencies. What's only there with them is [dev](crate::PathKind::Dev).
///
/// Features are resolved as Cargo's resolver 2 does. On a workspace using resolver 1, such as a
/// virtual workspace without `resolver = "2"`, Cargo may turn on features which Stowage leaves off,
/// since resolver 1 unifies features across build dependencies, dev-dependencies and platforms.
#[derive(Debug)]
pub struct Workspace {
    /// The directory holding the workspace's root `Cargo.toml`.
    root: PathBuf,
    graph: Graph,
    features: Features,
}

/// guppy's graph of a workspace, to find the features turning on an optional dependency, which
/// [`Graph`] leaves out.
#[derive(Debug)]
pub(crate) struct Features {
    /// guppy's graph, for resolving a workspace member's features again when they're needed.
    guppy: PackageGraph,
    /// The guppy ID of each package, in the order of the [`Graph`]'s packages.
    guppy_ids: Vec<guppy::PackageId>,
    /// The index of the package with each guppy ID.
    indexes: HashMap<guppy::PackageId, PackageIndex>,
}

/// The features turning on an optional dependency in a workspace member's resolution: a chain of
/// features, each turned on by the one before it, from the member to the optional dependency.
///
/// The chain starts at one of the member's own features, all of which are on, or at the member
/// itself, where one of its dependency declarations turns on features of the dependency, including
/// its default features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureChain {
    /// Each package on the chain in order, starting with the workspace member and ending with the
    /// package depending on the optional dependency, with its named features on the chain, in
    /// order. A package on the chain only because it depends on the next has none.
    ///
    /// Features turning on an optional dependency, such as `dep:serde`, are left out: each is
    /// followed by the dependency it turns on, as the next package or as the optional dependency.
    pub(crate) packages: Vec<(PackageIndex, Vec<String>)>,
}

/// A feature of a package built for a platform.
type FeatureNode<'g> = (FeatureId<'g>, Platform);

/// The features in one workspace member's resolution, to find the chains of features turning on its
/// optional dependencies.
pub(crate) struct MemberFeatures<'g> {
    features: &'g Features,
    member: &'g guppy::PackageId,
    build: Build,
    /// The platform the workspace member is built for.
    platform: Platform,
    /// Each feature with the features which turn it on, as described on [`turned_on_by`].
    turned_on_by: HashMap<FeatureNode<'g>, Vec<FeatureNode<'g>>>,
}

/// The workspace's dependency graph couldn't be loaded, for example because `cargo metadata`
/// failed.
#[derive(Debug, thiserror::Error)]
#[error("failed to load the workspace's dependency graph")]
pub struct LoadError(#[source] guppy::Error);

impl Workspace {
    /// Loads the workspace containing `manifest_path` (a `Cargo.toml`), by running
    /// `cargo metadata`.
    ///
    /// Cargo runs in the manifest's directory, since it finds its config files from the directory
    /// it runs in. So it reads the workspace's `.cargo/config.toml`, such as a source replacement
    /// for vendored packages, as `cargo build` in that directory would.
    ///
    /// # Errors
    ///
    /// Returns an error if `cargo metadata` fails, or its output can't be resolved.
    pub fn load_from(manifest_path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let manifest_path = manifest_path.as_ref();
        // Made absolute first, since a relative path is relative to the current directory. If
        // that can't be read, a relative path can't be resolved anyway.
        let manifest_path =
            std::path::absolute(manifest_path).unwrap_or_else(|_| manifest_path.to_owned());
        let mut command = MetadataCommand::new();
        // A missing directory is left to `cargo metadata` to report, along with the missing
        // manifest.
        if let Some(dir) = manifest_path.parent().filter(|dir| dir.is_dir()) {
            command.current_dir(dir);
        }
        command.manifest_path(&manifest_path);
        Self::from_command(command)
    }

    /// Loads the workspace containing the current directory, by running
    /// `cargo metadata` in it.
    ///
    /// # Errors
    ///
    /// Returns an error if `cargo metadata` fails, or its output can't be resolved.
    pub fn load_current_dir() -> Result<Self, LoadError> {
        Self::from_command(MetadataCommand::new())
    }

    fn from_command(mut command: MetadataCommand) -> Result<Self, LoadError> {
        let graph = PackageGraph::from_command(&mut command).map_err(LoadError)?;
        Self::from_package_graph(graph).map_err(LoadError)
    }

    fn from_package_graph(graph: PackageGraph) -> Result<Self, guppy::Error> {
        let mut metadata: Vec<PackageMetadata<'_>> = graph.packages().collect();
        // Sorted so that package order doesn't depend on guppy's internals.
        metadata.sort_by_cached_key(|package| {
            (
                package.name().to_owned(),
                package.version().clone(),
                origin(package),
            )
        });
        let guppy_ids: Vec<guppy::PackageId> = metadata
            .iter()
            .map(|package| package.id().clone())
            .collect();
        let indexes: HashMap<guppy::PackageId, PackageIndex> = guppy_ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), PackageIndex::from_index(index)))
            .collect();
        let packages = metadata.iter().map(package).collect();

        let members: Vec<PackageMetadata<'_>> = graph.workspace().iter().collect();
        let resolutions = resolve_all(&graph, &members, &indexes)?;

        Ok(Self {
            root: graph.workspace().root().as_std_path().to_owned(),
            graph: Graph::new(packages, resolutions),
            features: Features {
                guppy: graph,
                guppy_ids,
                indexes,
            },
        })
    }

    /// Returns how many workspace members there are.
    pub fn member_count(&self) -> usize {
        self.graph.resolutions().len()
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn graph(&self) -> &Graph {
        &self.graph
    }

    pub(crate) fn features(&self) -> &Features {
        &self.features
    }
}

impl Features {
    /// Returns whether the dependency of `edge` is optional, as described on [`is_optional`].
    pub(crate) fn is_optional(&self, edge: Edge) -> bool {
        self.optional_link(edge).is_some()
    }

    /// Finds the link of `edge`, if its dependency is optional, as described on
    /// [`is_optional`](Self::is_optional).
    fn optional_link(&self, edge: Edge) -> Option<PackageLink<'_>> {
        let from = &self.guppy_ids[edge.from.package.index()];
        let to = &self.guppy_ids[edge.to.package.index()];
        let metadata = self.guppy.metadata(from);
        debug_assert!(
            metadata.is_ok(),
            "a package in the graph has no metadata: {metadata:?}"
        );
        metadata
            .ok()?
            .direct_links()
            .find(|link| link.to().id() == to && is_optional(link, edge))
    }

    /// Resolves the features in `build` of `member`, which must be a workspace member.
    /// `None` if they can't be resolved, which doesn't happen, as the member was resolved with the
    /// same options when the graph was loaded. Debug builds panic instead.
    ///
    /// Features are resolved again for each call, rather than kept from loading, because keeping
    /// every member's features makes loading a big workspace much slower.
    pub(crate) fn member_features(
        &self,
        member: PackageIndex,
        build: Build,
    ) -> Option<MemberFeatures<'_>> {
        let member = &self.guppy_ids[member.index()];
        let metadata = self.guppy.metadata(member);
        debug_assert!(metadata.is_ok(), "a member has no metadata: {metadata:?}");
        let metadata = metadata.ok()?;
        let cargo_set = CargoSet::new(
            metadata.to_feature_set(StandardFeatures::All),
            self.guppy.feature_graph().resolve_none(),
            &cargo_options(build),
        );
        debug_assert!(
            cargo_set.is_ok(),
            "a member's features don't resolve again: {cargo_set:?}"
        );
        let cargo_set = cargo_set.ok()?;
        Some(MemberFeatures {
            features: self,
            member,
            build,
            platform: member_platform(&metadata),
            turned_on_by: turned_on_by(
                member,
                build,
                cargo_set.target_features(),
                cargo_set.host_features(),
            ),
        })
    }
}

impl MemberFeatures<'_> {
    /// Finds the shortest chain of features turning on the dependency of `edge`, if it's
    /// [optional](Features::is_optional). `edge` must be in the build whose features these
    /// are. `None` if it isn't optional, or no chain turns it on, which doesn't happen for an edge
    /// in the build. Debug builds panic instead of returning `None` for an optional
    /// edge.
    pub(crate) fn chain(&self, edge: Edge) -> Option<FeatureChain> {
        let link = self.features.optional_link(edge)?;
        let start = (
            FeatureId::new(
                link.from().id(),
                FeatureLabel::OptionalDependency(link.dep_name()),
            ),
            edge.from.platform,
        );

        // A breadth-first search back from the feature turning the dependency on, to the workspace
        // member.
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
        debug_assert!(
            false,
            "no chain of features turns on optional edge {edge:?} in the {:?} build",
            self.build
        );
        None
    }

    /// Returns whether a chain can start at `node`: the workspace member itself, or one of its own
    /// named features. Not one of its `dep:` features, as a named feature turns each of those on,
    /// and says more.
    fn is_member_root(&self, (feature, platform): FeatureNode<'_>) -> bool {
        feature.package_id() == self.member
            && platform == self.platform
            && !feature.is_optional_dependency()
    }

    /// Builds the chain from `root` to the start of a search, by following `next`.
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
        let mut packages: Vec<(PackageIndex, Vec<String>)> = Vec::new();
        for feature in features {
            let package = self.features.indexes[feature.package_id()];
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

/// Builds the package described by `metadata`.
fn package(metadata: &PackageMetadata<'_>) -> Package {
    Package {
        id: PackageId {
            name: metadata.name().to_owned(),
            version: metadata.version().to_string(),
            origin: origin(metadata),
        },
        workspace_member: metadata.in_workspace(),
        has_bin: metadata
            .build_targets()
            .any(|target| matches!(target.id(), BuildTargetId::Binary(_))),
    }
}

/// Returns where the package described by `metadata` comes from.
fn origin(metadata: &PackageMetadata<'_>) -> Origin {
    match metadata.source() {
        PackageSource::Workspace(path) | PackageSource::Path(path) => {
            Origin::Path(path.as_str().to_owned())
        }
        PackageSource::External(source) => Origin::External(source.to_owned()),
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

/// One of the two builds of a workspace member, as described on [`Resolution`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Build {
    Normal,
    Dev,
}

/// Returns the options for resolving `build` of a workspace member as described on [`Workspace`].
fn cargo_options(build: Build) -> CargoOptions<'static> {
    let mut options = CargoOptions::new();
    options
        .set_resolver(CargoResolverVersion::V2)
        .set_include_dev(build == Build::Dev)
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
    indexes: &HashMap<guppy::PackageId, PackageIndex>,
) -> Result<Vec<Resolution>, guppy::Error> {
    if members.is_empty() {
        return Ok(Vec::new());
    }
    // Each workspace member's resolution is independent of the others, so they're shared out
    // between threads, one for each available core, up to the number of members.
    let threads = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(members.len());
    // Workspace members' dependency trees vary a lot in size, so rather than a fixed share each,
    // every thread takes the next member as it finishes one.
    let next = AtomicUsize::new(0);
    let worker = || {
        let mut resolved = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(member) = members.get(index) else {
                return resolved;
            };
            resolved.push((index, resolve(graph, member, indexes)));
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

/// Resolves both builds of `member`.
fn resolve(
    graph: &PackageGraph,
    member: &PackageMetadata<'_>,
    indexes: &HashMap<guppy::PackageId, PackageIndex>,
) -> Result<Resolution, guppy::Error> {
    let cargo_set = |build| {
        CargoSet::new(
            member.to_feature_set(StandardFeatures::All),
            graph.feature_graph().resolve_none(),
            &cargo_options(build),
        )
    };
    let normal = cargo_set(Build::Normal)?;
    // Without dev-dependencies the two builds are the same, and resolving is slow.
    let dev = if member.direct_links().any(|link| link.dev().is_present()) {
        Some(cargo_set(Build::Dev)?)
    } else {
        None
    };

    let mut resolved = edges(&normal, member, indexes, false);
    if let Some(dev) = &dev {
        for edge in edges(dev, member, indexes, true) {
            let in_normal_build = Edge {
                dev_only: false,
                ..edge
            };
            if !resolved.contains(&in_normal_build) {
                resolved.insert(edge);
            }
        }
    }

    Ok(Resolution {
        source: indexes[member.id()],
        platform: member_platform(member),
        #[cfg(test)]
        features: features(dev.as_ref().unwrap_or(&normal), indexes),
        #[cfg(test)]
        normal_features: features(&normal, indexes),
        edges: resolved,
    })
}

/// Collects the edges of `cargo_set`, a build of `member`, each with `dev_only`.
fn edges(
    cargo_set: &CargoSet<'_>,
    member: &PackageMetadata<'_>,
    indexes: &HashMap<guppy::PackageId, PackageIndex>,
    dev_only: bool,
) -> BTreeSet<Edge> {
    let mut edges = BTreeSet::new();
    let mut add = |link: &PackageLink<'_>, from: Platform, to: Platform, kind: EdgeKind| {
        edges.insert(Edge {
            from: node(indexes, &link.from(), from),
            to: node(indexes, &link.to(), to),
            kind,
            dev_only,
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
        if let Some(kind) = host_kind(&link, member, cargo_set.host_features()) {
            add(&link, Platform::Host, Platform::Host, kind);
        }
    }

    edges
}

/// Returns the node of `package` on `platform`. Every package returned by guppy is one of its
/// graph's packages, so it's always in `indexes`.
fn node(
    indexes: &HashMap<guppy::PackageId, PackageIndex>,
    package: &PackageMetadata<'_>,
    platform: Platform,
) -> Node {
    Node {
        package: indexes[package.id()],
        platform,
    }
}

/// Maps each feature in a workspace member's resolution with the features which turn it on, from
/// the features on the target and on the host. Each list is sorted, so a search picks the same
/// chain of equally short ones every time. A link from a package to its own base feature is left
/// out, as it turns nothing on.
///
/// A feature on the target turns on one on the host only through a build-dependency, or a
/// dependency on a proc macro.
fn turned_on_by<'g>(
    member: &guppy::PackageId,
    build: Build,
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
            let followed = declared != DependencyKind::Development
                || (build == Build::Dev && from.package_id() == member);
            if followed && !link.status_for_kind(declared).is_never() {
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

/// Returns whether the dependency of `link` is optional in every declaration giving `edge`, on
/// every platform. A declaration gives `edge` if it gives an edge between the same platforms, and
/// dev only if `edge` is: a package on the host has a single edge for its normal and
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

/// Returns the edges given by a declaration of a dependency on a package, from a package on each
/// platform to the dependency, with their kinds. A proc macro is always on the host, and only runs
/// while the package depending on it is built.
///
/// These are the edges a declaration can give. Which of them are in a workspace member's resolution
/// depends on what's built: for example, a dependency's dev-dependencies are never built.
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

/// Collects the named features enabled on each node of `cargo_set`.
#[cfg(test)]
fn features(
    cargo_set: &CargoSet<'_>,
    indexes: &HashMap<guppy::PackageId, PackageIndex>,
) -> BTreeMap<Node, BTreeSet<String>> {
    let mut features = BTreeMap::new();
    for (platform, feature_set) in cargo_set.all_features() {
        for list in feature_set.packages_with_features(DependencyDirection::Forward) {
            features.insert(
                node(indexes, list.package(), platform.into()),
                list.named_features().map(str::to_owned).collect(),
            );
        }
    }
    features
}

/// Returns the platform a workspace member is built for: the host for a proc macro, as by Cargo,
/// and the target for anything else.
fn member_platform(member: &PackageMetadata<'_>) -> Platform {
    if member.is_proc_macro() {
        Platform::Host
    } else {
        Platform::Target
    }
}

/// Returns the kind of a link followed by `CargoSet` from a package on the host platform, with
/// `features` on there, or `None` if Cargo doesn't follow it when building `member`.
///
/// Cargo builds only `member`'s own dev-dependencies. `CargoSet` also follows those of every proc
/// macro and build-dependency of a package on the target platform, though it doesn't turn on their
/// features: <https://github.com/guppy-rs/guppy/issues/845>.
fn host_kind(
    link: &PackageLink<'_>,
    member: &PackageMetadata<'_>,
    features: &FeatureSet<'_>,
) -> Option<EdgeKind> {
    let from = link.from();
    let is_on = |label| matches!(features.contains((from.id(), label)), Ok(true));
    // Reached only through a link which Cargo doesn't follow.
    if !is_on(FeatureLabel::Base) {
        return None;
    }
    let is_built = |declared: DependencyReq<'_>| {
        let status = declared.status();
        !status.required_status().is_never()
            || (!status.optional_status().is_never()
                && is_on(FeatureLabel::OptionalDependency(link.dep_name())))
    };
    if is_built(link.normal()) {
        Some(EdgeKind::Normal)
    } else if from.has_build_script() && is_built(link.build()) {
        Some(EdgeKind::Build)
    } else if from.id() == member.id() && is_built(link.dev()) {
        Some(EdgeKind::Dev)
    } else {
        None
    }
}

/// Returns the kind of a link followed by `CargoSet` from a package on the target platform. It is
/// dev only when it comes from the source, because a dependency's dev-dependencies are never
/// built.
fn normal_or_dev(link: &PackageLink<'_>) -> EdgeKind {
    if link.normal().is_present() {
        EdgeKind::Normal
    } else {
        EdgeKind::Dev
    }
}
