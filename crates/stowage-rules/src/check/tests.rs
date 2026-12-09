//! Tests of the path search and of finding the ways in, over resolutions built by hand, and of
//! rendering details missing from the fixture workspaces' reports.
//!
//! The example tests cover chosen cases, such as which of several paths is reported. The property
//! tests check what must hold for any well-formed resolution, as described on [`scenarios`].

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use proptest::sample::{select, subsequence};

use super::{Path, Step, WaysIn, search, steps, ways_in};
use crate::graph::{Edge, EdgeKind, Node, PackageId, Platform, Resolution};
use crate::rule::{PathKind, Reach};

/// The index of every resolution's source crate.
const SOURCE: usize = 0;

const ALL_KINDS: [PathKind; 3] = [PathKind::Normal, PathKind::Build, PathKind::Dev];

fn id(index: usize) -> PackageId {
    PackageId::from_index(index)
}

fn on_target(index: usize) -> Node {
    Node {
        package: id(index),
        platform: Platform::Target,
    }
}

fn on_host(index: usize) -> Node {
    Node {
        package: id(index),
        platform: Platform::Host,
    }
}

fn normal(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Normal,
    }
}

fn build(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Build,
    }
}

fn dev(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Dev,
    }
}

fn resolution(edges: impl IntoIterator<Item = Edge>) -> Resolution {
    Resolution {
        source: id(SOURCE),
        // The search doesn't read features.
        features: BTreeMap::new(),
        edges: edges.into_iter().collect(),
    }
}

/// Searches for paths of every kind.
fn reports(edges: &[Edge], targets: &[usize], reach: Reach) -> BTreeMap<PackageId, Path> {
    reports_of_kinds(edges, targets, &ALL_KINDS, reach)
}

fn reports_of_kinds(
    edges: &[Edge],
    targets: &[usize],
    kinds: &[PathKind],
    reach: Reach,
) -> BTreeMap<PackageId, Path> {
    let targets: BTreeSet<PackageId> = targets.iter().copied().map(id).collect();
    let is_target = |package| targets.contains(&package);
    let steps = steps(&resolution(edges.iter().copied()), is_target, reach);
    search(&steps, is_target, &kinds.iter().copied().collect())
}

fn path(kind: PathKind, edges: &[Edge]) -> Path {
    Path {
        edges: edges.to_vec(),
        kind,
    }
}

mod examples {
    use super::*;

    const S: usize = SOURCE;
    const A: usize = 1;
    const B: usize = 2;
    const C: usize = 3;
    const T: usize = 4;
    const U: usize = 5;

    #[test]
    fn the_shortest_path_is_reported() {
        let via_a_and_b = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        let via_c = [
            normal(on_target(S), on_target(C)),
            normal(on_target(C), on_target(T)),
        ];
        let edges = [&via_a_and_b[..], &via_c[..]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &via_c))])
        );
    }

    #[test]
    fn of_equally_short_paths_the_first_in_package_order_is_reported() {
        let via_b = [
            normal(on_target(S), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        let via_a = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        let edges = [via_b, via_a].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &via_a))])
        );
    }

    #[test]
    fn a_more_serious_kind_beats_a_shorter_path() {
        let build_path = [build(on_target(S), on_host(T))];
        let normal_path = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        let edges = [&build_path[..], &normal_path[..]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &normal_path))])
        );
    }

    /// Such as a crate that's a dev-dependency of the source, and also a normal dependency of one
    /// of the source's other dependencies.
    #[test]
    fn a_crate_reached_first_by_a_less_serious_path_is_still_searched_through() {
        let dev_path = [
            dev(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        let normal_path = [
            normal(on_target(S), on_target(B)),
            normal(on_target(B), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        let edges = [&dev_path[..], &normal_path[..]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &normal_path))])
        );
    }

    #[test]
    fn only_paths_of_the_given_kinds_are_reported() {
        let build_path = [build(on_target(S), on_host(T))];
        let normal_path = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        let edges = [&build_path[..], &normal_path[..]].concat();
        assert_eq!(
            reports_of_kinds(&edges, &[T], &[PathKind::Build], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Build, &build_path))])
        );
        assert_eq!(
            reports_of_kinds(&edges, &[T], &[PathKind::Dev], Reach::Transitive),
            BTreeMap::new()
        );
    }

    /// The kind of a path is the kind of its least serious edge, and edges between host packages
    /// are build edges, as described on [`Path`].
    #[test]
    fn each_path_has_the_kind_of_its_least_serious_edge() {
        let cases = [
            (
                "normal all the way",
                vec![
                    normal(on_target(S), on_target(A)),
                    normal(on_target(A), on_target(T)),
                ],
                PathKind::Normal,
            ),
            (
                "a normal edge into a proc macro",
                vec![normal(on_target(S), on_host(T))],
                PathKind::Normal,
            ),
            (
                "out of a proc macro",
                vec![
                    normal(on_target(S), on_host(A)),
                    build(on_host(A), on_host(T)),
                ],
                PathKind::Build,
            ),
            (
                "a build edge after normal ones",
                vec![
                    normal(on_target(S), on_target(A)),
                    build(on_target(A), on_host(T)),
                ],
                PathKind::Build,
            ),
            (
                "a dev first edge",
                vec![
                    dev(on_target(S), on_target(A)),
                    normal(on_target(A), on_target(T)),
                ],
                PathKind::Dev,
            ),
            (
                "a dev first edge, then a build edge",
                vec![
                    dev(on_target(S), on_target(A)),
                    build(on_target(A), on_host(T)),
                ],
                PathKind::Dev,
            ),
        ];
        for (name, edges, kind) in cases {
            assert_eq!(
                reports(&edges, &[T], Reach::Transitive),
                BTreeMap::from([(id(T), path(kind, &edges))]),
                "{name}"
            );
        }
    }

    #[test]
    fn a_path_stops_at_the_first_target() {
        let to_t = [normal(on_target(S), on_target(T))];
        let t_to_u = [normal(on_target(T), on_target(U))];
        let edges = [to_t, t_to_u].concat();
        assert_eq!(
            reports(&edges, &[T, U], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &to_t))])
        );
    }

    #[test]
    fn a_target_beyond_another_is_reported_by_a_path_around_it() {
        let to_t = [normal(on_target(S), on_target(T))];
        let t_to_u = [normal(on_target(T), on_target(U))];
        let around_t = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(U)),
        ];
        let edges = [&to_t[..], &t_to_u[..], &around_t[..]].concat();
        assert_eq!(
            reports(&edges, &[T, U], Reach::Transitive),
            BTreeMap::from([
                (id(T), path(PathKind::Normal, &to_t)),
                (id(U), path(PathKind::Normal, &around_t)),
            ])
        );
    }

    #[test]
    fn a_direct_search_follows_only_the_sources_own_dependencies() {
        let two_hops_to_t = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        let one_hop_to_u = [build(on_target(S), on_host(U))];
        let edges = [&two_hops_to_t[..], &one_hop_to_u[..]].concat();
        assert_eq!(
            reports(&edges, &[T, U], Reach::Direct),
            BTreeMap::from([(id(U), path(PathKind::Build, &one_hop_to_u))])
        );
    }

    /// A dependency's dev-dependencies are never built, so a resolution doesn't contain them.
    /// This checks that the search ignores them anyway.
    #[test]
    fn dev_edges_after_the_first_hop_are_ignored() {
        let edges = [
            normal(on_target(S), on_target(A)),
            dev(on_target(A), on_target(T)),
        ];
        assert_eq!(reports(&edges, &[T], Reach::Transitive), BTreeMap::new());
    }

    #[test]
    fn the_source_is_never_reported() {
        // A dev-dependency of the source can depend on the source.
        let edges = [
            dev(on_target(S), on_target(A)),
            normal(on_target(A), on_target(S)),
        ];
        assert_eq!(reports(&edges, &[S], Reach::Transitive), BTreeMap::new());
    }

    #[test]
    fn cycles_are_searched_once() {
        let to_t = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        let back_to_a = normal(on_target(B), on_target(A));
        let edges = [&to_t[..], &[back_to_a]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(id(T), path(PathKind::Normal, &to_t))])
        );
    }
}

/// Which crates bring each target in, as listed in a report's blocks.
mod ways_in {
    use super::*;

    const S: usize = SOURCE;
    const M: usize = 1;
    const N: usize = 2;
    const A: usize = 3;
    const B: usize = 4;
    const T: usize = 5;
    const U: usize = 6;

    /// The members besides the source, which is always one.
    const MEMBERS: [usize; 2] = [M, N];

    /// A way in to `target`: `member`'s dependency on `dependency`, by an edge of `kind`.
    type Way = (PackageId, PackageId, PackageId, EdgeKind);

    fn way(target: usize, member: usize, dependency: usize, kind: EdgeKind) -> Way {
        (id(target), id(member), id(dependency), kind)
    }

    /// The ways in to `targets` for paths of `kinds`, in order.
    fn ways_of_kinds(
        edges: &[Edge],
        targets: &[usize],
        kinds: &[PathKind],
        reach: Reach,
    ) -> Vec<Way> {
        let targets: BTreeSet<PackageId> = targets.iter().copied().map(id).collect();
        let members: BTreeSet<PackageId> =
            [SOURCE].iter().chain(&MEMBERS).copied().map(id).collect();
        let is_target = |package| targets.contains(&package);
        let steps = steps(&resolution(edges.iter().copied()), is_target, reach);
        ways_in(
            &steps,
            is_target,
            |package| members.contains(&package),
            &kinds.iter().copied().collect(),
        )
        .into_iter()
        .flat_map(|(target, ways)| {
            ways.into_iter()
                .map(move |((member, dependency), kind)| (target, member, dependency, kind))
        })
        .collect()
    }

    fn ways(edges: &[Edge], targets: &[usize]) -> Vec<Way> {
        ways_of_kinds(edges, targets, &ALL_KINDS, Reach::Transitive)
    }

    #[test]
    fn a_members_dependency_outside_the_workspace_is_a_way_in() {
        let edges = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        assert_eq!(ways(&edges, &[T]), [way(T, S, A, EdgeKind::Normal)]);
    }

    #[test]
    fn a_members_dependency_on_the_target_is_a_way_in() {
        // `M` is the target here, so it's a member depending on a member.
        let edges = [
            normal(on_target(S), on_target(N)),
            normal(on_target(N), on_target(M)),
        ];
        assert_eq!(ways(&edges, &[M]), [way(M, N, M, EdgeKind::Normal)]);
    }

    #[test]
    fn a_dependency_on_another_member_is_not_a_way_in() {
        // `S` reaches `T` only through `M`, so fixing `M` fixes `S`.
        let edges = [
            normal(on_target(S), on_target(M)),
            normal(on_target(M), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        assert_eq!(ways(&edges, &[T]), [way(T, M, A, EdgeKind::Normal)]);
    }

    #[test]
    fn every_path_is_included_not_just_the_shortest() {
        let edges = [
            normal(on_target(S), on_target(T)),
            normal(on_target(S), on_target(M)),
            normal(on_target(M), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        assert_eq!(
            ways(&edges, &[T]),
            [
                way(T, S, T, EdgeKind::Normal),
                way(T, M, A, EdgeKind::Normal)
            ]
        );
    }

    #[test]
    fn a_dependency_on_no_path_to_the_target_is_not_a_way_in() {
        let edges = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
            normal(on_target(S), on_target(B)),
        ];
        assert_eq!(ways(&edges, &[T]), [way(T, S, A, EdgeKind::Normal)]);
    }

    #[test]
    fn each_target_has_its_own_ways_in() {
        let edges = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
            normal(on_target(S), on_target(B)),
            normal(on_target(B), on_target(U)),
        ];
        assert_eq!(
            ways(&edges, &[T, U]),
            [
                way(T, S, A, EdgeKind::Normal),
                way(U, S, B, EdgeKind::Normal)
            ]
        );
    }

    #[test]
    fn a_path_stops_at_the_first_target() {
        // `U` is reached only through `T`, so it isn't brought in at all.
        let edges = [
            normal(on_target(S), on_target(T)),
            normal(on_target(T), on_target(U)),
        ];
        assert_eq!(ways(&edges, &[T, U]), [way(T, S, T, EdgeKind::Normal)]);
    }

    #[test]
    fn dev_edges_after_the_first_hop_are_ignored() {
        let edges = [
            normal(on_target(S), on_target(M)),
            dev(on_target(M), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        assert_eq!(ways(&edges, &[T]), []);
    }

    #[test]
    fn a_direct_search_follows_only_the_sources_own_dependencies() {
        let edges = [
            normal(on_target(S), on_target(T)),
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(U)),
        ];
        assert_eq!(
            ways_of_kinds(&edges, &[T, U], &ALL_KINDS, Reach::Direct),
            [way(T, S, T, EdgeKind::Normal)]
        );
    }

    #[test]
    fn only_paths_of_the_given_kinds_bring_a_target_in() {
        // Through `A` the path is normal. Through `B` it's a build path, because of the build edge
        // after `B`, so `B` isn't a way in for a rule against normal paths.
        let edges = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
            normal(on_target(S), on_target(B)),
            build(on_target(B), on_host(T)),
        ];
        assert_eq!(
            ways_of_kinds(&edges, &[T], &[PathKind::Normal], Reach::Transitive),
            [way(T, S, A, EdgeKind::Normal)]
        );
        assert_eq!(
            ways_of_kinds(&edges, &[T], &[PathKind::Build], Reach::Transitive),
            [way(T, S, B, EdgeKind::Normal)]
        );
    }

    #[test]
    fn a_way_in_has_the_most_serious_kind_of_its_edges() {
        // `S` depends on `A` both normally and as a dev-dependency.
        let edges = [
            dev(on_target(S), on_target(A)),
            normal(on_target(S), on_target(A)),
            build(on_target(S), on_host(B)),
            normal(on_target(A), on_target(T)),
            normal(on_host(B), on_host(T)),
        ];
        assert_eq!(
            ways(&edges, &[T]),
            [
                way(T, S, A, EdgeKind::Normal),
                way(T, S, B, EdgeKind::Build)
            ]
        );
    }
}

mod properties {
    use super::*;

    /// The most packages in a generated resolution. Small graphs still have every shape of path,
    /// and failures shrink to something readable.
    const MAX_PACKAGES: usize = 8;

    /// A search to run: a resolution, and the arguments to search it with.
    #[derive(Debug)]
    struct Scenario {
        edges: BTreeSet<Edge>,
        targets: BTreeSet<PackageId>,
        /// The workspace members, which always include the source.
        members: BTreeSet<PackageId>,
        kinds: BTreeSet<PathKind>,
        reach: Reach,
    }

    impl Scenario {
        fn is_target(&self, package: PackageId) -> bool {
            self.targets.contains(&package)
        }

        fn steps(&self) -> Vec<Step> {
            steps(
                &resolution(self.edges.iter().copied()),
                |package| self.is_target(package),
                self.reach,
            )
        }

        fn search(&self) -> BTreeMap<PackageId, Path> {
            search(
                &self.steps(),
                |package| self.is_target(package),
                &self.kinds,
            )
        }

        fn ways_in(&self) -> BTreeMap<PackageId, WaysIn> {
            ways_in(
                &self.steps(),
                |package| self.is_target(package),
                |package| self.members.contains(&package),
                &self.kinds,
            )
        }
    }

    /// The edges that Cargo can produce in a resolution, as described on
    /// [`crate::graph::Graph`].
    #[derive(Debug, Clone, Copy)]
    enum Shape {
        /// A normal dependency.
        Normal,
        /// A dev-dependency, which only the source crate has.
        Dev,
        /// A build dependency, which runs on the host.
        Build,
        /// A normal dependency on a proc macro, which runs on the host.
        NormalProcMacro,
        /// A dev-dependency on a proc macro, which only the source crate has.
        DevProcMacro,
        /// Any dependency of a package on the host, which is a build edge.
        OnHost,
    }

    const SHAPES: [Shape; 6] = [
        Shape::Normal,
        Shape::Dev,
        Shape::Build,
        Shape::NormalProcMacro,
        Shape::DevProcMacro,
        Shape::OnHost,
    ];

    /// An edge of `shape` from package `from` to package `to`, or `None` if Cargo can't produce
    /// it: a package depending on itself, or the source crate on the host, which would be a
    /// cycle through a build dependency or a proc macro.
    fn edge(shape: Shape, from: usize, to: usize) -> Option<Edge> {
        let edge = match shape {
            Shape::Normal => normal(on_target(from), on_target(to)),
            Shape::Dev => dev(on_target(SOURCE), on_target(to)),
            Shape::Build => build(on_target(from), on_host(to)),
            Shape::NormalProcMacro => normal(on_target(from), on_host(to)),
            Shape::DevProcMacro => dev(on_target(SOURCE), on_host(to)),
            Shape::OnHost => build(on_host(from), on_host(to)),
        };
        let well_formed = edge.from != edge.to && edge.to != on_host(SOURCE);
        well_formed.then_some(edge)
    }

    /// Searches of well-formed resolutions: any edges that Cargo can produce, including cycles
    /// through the source's dev-dependencies. Any package can be a target, including the source,
    /// and any can be a workspace member besides the source, which always is one. The search can
    /// use any non-empty set of kinds, with either reach.
    fn scenarios() -> impl Strategy<Value = Scenario> {
        (2..=MAX_PACKAGES)
            .prop_flat_map(|packages| {
                (
                    proptest::collection::vec(
                        (select(SHAPES.to_vec()), 0..packages, 0..packages),
                        0..=packages * 3,
                    ),
                    subsequence((0..packages).collect::<Vec<_>>(), 0..=packages),
                    subsequence((1..packages).collect::<Vec<_>>(), 0..packages),
                    subsequence(ALL_KINDS.to_vec(), 1..=ALL_KINDS.len()),
                    select(vec![Reach::Direct, Reach::Transitive]),
                )
            })
            .prop_map(|(edges, targets, members, kinds, reach)| Scenario {
                edges: edges
                    .into_iter()
                    .filter_map(|(shape, from, to)| edge(shape, from, to))
                    .collect(),
                targets: targets.into_iter().map(id).collect(),
                members: [SOURCE].into_iter().chain(members).map(id).collect(),
                kinds: kinds.into_iter().collect(),
                reach,
            })
    }

    /// The nodes a path visits, in order, starting with the source.
    fn nodes(path: &Path) -> Vec<Node> {
        let first = path.edges.first().map(|edge| edge.from);
        first
            .into_iter()
            .chain(path.edges.iter().map(|edge| edge.to))
            .collect()
    }

    fn edge_path_kind(kind: EdgeKind) -> PathKind {
        match kind {
            EdgeKind::Normal => PathKind::Normal,
            EdgeKind::Build => PathKind::Build,
            EdgeKind::Dev => PathKind::Dev,
        }
    }

    /// The targets that the search's reach gets to from the source, without passing through
    /// another target or following a dev edge after the first hop, whatever the kind of path.
    fn reachable_targets(scenario: &Scenario) -> BTreeSet<PackageId> {
        let start = on_target(SOURCE);
        let max_hops = match scenario.reach {
            Reach::Direct => 1,
            Reach::Transitive => usize::MAX,
        };
        let mut seen = BTreeSet::from([start]);
        let mut frontier = vec![start];
        let mut found = BTreeSet::new();
        let mut hops = 0;
        while !frontier.is_empty() && hops < max_hops {
            hops += 1;
            let mut next = Vec::new();
            for node in frontier {
                for edge in scenario.edges.iter().filter(|edge| edge.from == node) {
                    if edge.kind == EdgeKind::Dev && node != start {
                        continue;
                    }
                    if !seen.insert(edge.to) {
                        continue;
                    }
                    if edge.to.package != id(SOURCE) && scenario.targets.contains(&edge.to.package)
                    {
                        found.insert(edge.to.package);
                    } else {
                        next.push(edge.to);
                    }
                }
            }
            frontier = next;
        }
        found
    }

    proptest! {
        /// Property 1: each path starts at the source on the target platform, ends at the target
        /// it's reported for, and is made of the resolution's edges, joined end to end. A direct
        /// search's paths are a single edge.
        #[test]
        fn each_path_is_made_of_edges_from_the_source_to_its_target(scenario in scenarios()) {
            for (target, path) in scenario.search() {
                prop_assert_eq!(path.edges.first().map(|edge| edge.from), Some(on_target(SOURCE)));
                prop_assert_eq!(path.edges.last().map(|edge| edge.to.package), Some(target));
                for pair in path.edges.windows(2) {
                    prop_assert_eq!(pair[0].to, pair[1].from, "{:?} isn't joined end to end", path);
                }
                for edge in &path.edges {
                    prop_assert!(scenario.edges.contains(edge), "{edge:?} isn't in the resolution");
                }
                if scenario.reach == Reach::Direct {
                    prop_assert_eq!(path.edges.len(), 1, "a direct search reported {:?}", path);
                }
            }
        }

        /// Property 2: only targets are reported, never the source, and a path passes through no
        /// target before its last node.
        #[test]
        fn each_path_stops_at_the_first_target(scenario in scenarios()) {
            for (target, path) in scenario.search() {
                prop_assert_ne!(target, id(SOURCE), "the source is reported as a target");
                prop_assert!(
                    scenario.targets.contains(&target),
                    "{target:?} is reported, but isn't a target"
                );
                let nodes = nodes(&path);
                for node in &nodes[1..nodes.len() - 1] {
                    prop_assert!(
                        !scenario.targets.contains(&node.package),
                        "{path:?} passes through the target {node:?}"
                    );
                }
            }
        }

        /// Property 3: no path visits a node twice.
        #[test]
        fn no_path_visits_a_node_twice(scenario in scenarios()) {
            for path in scenario.search().values() {
                let nodes = nodes(path);
                let distinct: BTreeSet<_> = nodes.iter().collect();
                prop_assert_eq!(distinct.len(), nodes.len(), "{:?} has a cycle", path);
            }
        }

        /// Property 4: a dev edge can only be the first edge of a path.
        #[test]
        fn dev_edges_are_only_first(scenario in scenarios()) {
            for path in scenario.search().values() {
                prop_assert!(
                    path.edges[1..].iter().all(|edge| edge.kind != EdgeKind::Dev),
                    "{path:?} has a dev edge after the first"
                );
            }
        }

        /// Property 5: each path has the kind of its least serious edge, and that kind is one
        /// of the kinds searched for.
        #[test]
        fn each_path_has_the_kind_of_its_edges(scenario in scenarios()) {
            for path in scenario.search().values() {
                let least_serious = path.edges.iter().map(|edge| edge_path_kind(edge.kind)).max();
                prop_assert_eq!(Some(path.kind), least_serious);
                prop_assert!(
                    scenario.kinds.contains(&path.kind),
                    "{path:?} is reported, but {:?} paths weren't searched for",
                    path.kind
                );
            }
        }

        /// Property 6: every target the search's reach gets to is reported when searching
        /// for every kind, and no other target is reported for any kinds.
        #[test]
        fn every_reachable_target_is_reported(scenario in scenarios()) {
            let reported: BTreeSet<PackageId> = scenario.search().into_keys().collect();
            let reachable = reachable_targets(&scenario);
            if scenario.kinds.len() == ALL_KINDS.len() {
                prop_assert_eq!(reported, reachable);
            } else {
                prop_assert!(
                    reported.is_subset(&reachable),
                    "reported {reported:?} includes targets that aren't reachable: {reachable:?}"
                );
            }
        }

        /// Property 7: a normal edge from the source straight to a target is the path reported
        /// for it, whatever other paths there are, when searching for normal paths.
        #[test]
        fn a_normal_edge_from_the_source_is_reported(
            mut scenario in scenarios(),
            target in 1..MAX_PACKAGES,
        ) {
            // Made a target, and normal paths searched for, rather than discarding scenarios
            // where they aren't, which would discard about half of them.
            scenario.targets.insert(id(target));
            scenario.kinds.insert(PathKind::Normal);
            let shortcut = normal(on_target(SOURCE), on_target(target));
            scenario.edges.insert(shortcut);
            prop_assert_eq!(
                scenario.search().remove(&id(target)),
                Some(path(PathKind::Normal, &[shortcut]))
            );
        }

        /// Property 8: a target has ways in exactly when a path to it is reported, so a report
        /// never lists ways in to a target it doesn't report, or reports a target with none.
        #[test]
        fn a_target_has_ways_in_exactly_when_it_is_reported(scenario in scenarios()) {
            let reported: BTreeSet<PackageId> = scenario.search().into_keys().collect();
            let ways_in = scenario.ways_in();
            let brought_in: BTreeSet<PackageId> = ways_in.keys().copied().collect();
            prop_assert_eq!(reported, brought_in);
            for (target, ways) in ways_in {
                prop_assert!(!ways.is_empty(), "{target:?} has an empty set of ways in");
            }
        }

        /// Property 9: each edge of a reported path from a member, to a crate outside the
        /// workspace or to the target, is one of the target's ways in. So a reported path leaves
        /// the workspace by a listed way in.
        #[test]
        fn a_reported_path_leaves_the_workspace_by_a_way_in(scenario in scenarios()) {
            let ways_in = scenario.ways_in();
            for (target, path) in scenario.search() {
                let ways = ways_in.get(&target);
                for edge in &path.edges {
                    let from_member = scenario.members.contains(&edge.from.package);
                    let out = !scenario.members.contains(&edge.to.package)
                        || edge.to.package == target;
                    if from_member && out {
                        prop_assert!(
                            ways.is_some_and(|ways| {
                                ways.contains_key(&(edge.from.package, edge.to.package))
                            }),
                            "{edge:?} on {path:?} isn't a way in to {target:?}: {ways:?}"
                        );
                    }
                }
            }
        }

        /// Property 10: removing every way in to a target leaves no forbidden path to it, as a
        /// report promises when it lists them.
        #[test]
        fn removing_the_ways_in_to_a_target_stops_it_being_reported(scenario in scenarios()) {
            for (target, ways) in scenario.ways_in() {
                let without = Scenario {
                    edges: scenario
                        .edges
                        .iter()
                        .filter(|edge| !ways.contains_key(&(edge.from.package, edge.to.package)))
                        .copied()
                        .collect(),
                    targets: scenario.targets.clone(),
                    members: scenario.members.clone(),
                    kinds: scenario.kinds.clone(),
                    reach: scenario.reach,
                };
                prop_assert!(
                    !without.search().contains_key(&target),
                    "{target:?} is still reported without its ways in {ways:?}"
                );
            }
        }
    }
}

/// Rendering details missing from the fixture workspaces' reports, over reports built by hand. The
/// fixtures' reports are snapshotted in `tests/check.rs`.
mod rendering {
    use super::super::{Hop, Report, Violation, WayIn};
    use super::*;

    fn hop(name: &str) -> Hop {
        Hop {
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
        }
    }

    /// A violation of rule `r` from `source` to `t` along `path`, of `kind`, with `ways_in` as
    /// (member, dependency, kind).
    fn violation(
        source: &str,
        path: &[&str],
        kind: PathKind,
        ways_in: &[(&str, &str, EdgeKind)],
    ) -> Violation {
        violation_of("t", source, path, kind, ways_in)
    }

    /// A violation as made by [`violation`], to `target`, the last crate of `path`.
    fn violation_of(
        target: &str,
        source: &str,
        path: &[&str],
        kind: PathKind,
        ways_in: &[(&str, &str, EdgeKind)],
    ) -> Violation {
        Violation {
            rule: "r".to_owned(),
            reason: "Because.".to_owned(),
            source: source.to_owned(),
            source_version: "1.0.0".to_owned(),
            target: target.to_owned(),
            target_version: "1.0.0".to_owned(),
            target_group: None,
            kind,
            path: path.iter().map(|name| hop(name)).collect(),
            ways_in: ways_in
                .iter()
                .map(|&(member, dependency, kind)| WayIn {
                    member: hop(member),
                    dependency: hop(dependency),
                    kind,
                })
                .collect(),
        }
    }

    fn report(violations: Vec<Violation>) -> String {
        Report {
            violations,
            warnings: Vec::new(),
            ambiguous_names: BTreeSet::new(),
        }
        .to_string()
    }

    #[test]
    fn a_dependency_on_the_target_is_labelled_with_its_kind() {
        let violations = vec![
            violation("a", &["t"], PathKind::Dev, &[("a", "t", EdgeKind::Dev)]),
            // `b` depends on `t` only at build time, but reaches it normally through `x`.
            violation(
                "b",
                &["x", "t"],
                PathKind::Normal,
                &[("b", "t", EdgeKind::Build), ("b", "x", EdgeKind::Normal)],
            ),
        ];
        insta::assert_snapshot!(report(violations), @r"
        error[r]: 2 members depend on t
          e.g. a → t (dev)
          brought in by:
          - a (dev)
          - b (build), and via x
          reason: Because.

        2 violations of 1 rule
        ");
    }

    #[test]
    fn a_way_in_found_by_several_violations_has_its_most_serious_kind() {
        // `m`'s dev-dependency on `x` is followed only when `m` is the source. From `s`, its normal
        // dependency on `x` is.
        let violations = vec![
            violation(
                "m",
                &["x", "t"],
                PathKind::Dev,
                &[("m", "x", EdgeKind::Dev)],
            ),
            violation(
                "s",
                &["m", "x", "t"],
                PathKind::Normal,
                &[("m", "x", EdgeKind::Normal)],
            ),
        ];
        insta::assert_snapshot!(report(violations), @r"
        error[r]: 2 members depend on t
          e.g. m → x → t (dev)
          brought in by:
          - m via x
          reason: Because.

        2 violations of 1 rule
        ");
    }

    #[test]
    fn blocks_are_ordered_by_their_first_member_then_target() {
        // In the order of a report's violations: by source, then target. `a` comes first, so the
        // block for `t2` does, though `t1` comes first by name.
        let violations = vec![
            violation_of(
                "t2",
                "a",
                &["t2"],
                PathKind::Normal,
                &[("a", "t2", EdgeKind::Normal)],
            ),
            violation_of(
                "t1",
                "b",
                &["t1"],
                PathKind::Normal,
                &[("b", "t1", EdgeKind::Normal)],
            ),
            violation_of(
                "t2",
                "b",
                &["t2"],
                PathKind::Normal,
                &[("b", "t2", EdgeKind::Normal)],
            ),
        ];
        insta::assert_snapshot!(report(violations), @"
        error[r]: 2 members depend on t2
          e.g. a → t2
          brought in by:
          - a
          - b
          reason: Because.

        error[r]: b depends on t1
          b → t1
          reason: Because.

        3 violations of 1 rule
        ");
    }
}
