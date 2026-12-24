//! Tests of the path search and of finding the ways in, over resolutions built by hand.
//!
//! The example tests cover chosen cases, such as which of several paths is reported. The property
//! tests check what must hold for any well-formed resolution, as described on [`scenarios`].

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use proptest::sample::{select, subsequence};

use super::{Path, Step, WaysIn, search, steps, ways_in};
use crate::graph::{Edge, EdgeKind, Node, PackageIndex, Platform, Resolution};
use crate::rule::{PathKind, Reach};

/// The index of every resolution's source package.
const SOURCE: usize = 0;

const ALL_KINDS: [PathKind; 3] = [PathKind::Normal, PathKind::Build, PathKind::Dev];

fn at(index: usize) -> PackageIndex {
    PackageIndex::from_index(index)
}

fn on_target(index: usize) -> Node {
    Node {
        package: at(index),
        platform: Platform::Target,
    }
}

fn on_host(index: usize) -> Node {
    Node {
        package: at(index),
        platform: Platform::Host,
    }
}

fn normal(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Normal,
        dev_only: false,
    }
}

fn build(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Build,
        dev_only: false,
    }
}

fn dev(from: Node, to: Node) -> Edge {
    Edge {
        from,
        to,
        kind: EdgeKind::Dev,
        dev_only: true,
    }
}

/// Makes `edge` one which is only in the source package's dev build, such as one turned on by a
/// dev-dependency's features.
fn dev_only(edge: Edge) -> Edge {
    Edge {
        dev_only: true,
        ..edge
    }
}

fn resolution(edges: impl IntoIterator<Item = Edge>) -> Resolution {
    resolution_on(Platform::Target, edges)
}

/// Builds a resolution of a source package built for `platform`: the host for a proc macro.
fn resolution_on(platform: Platform, edges: impl IntoIterator<Item = Edge>) -> Resolution {
    Resolution {
        source: at(SOURCE),
        platform,
        // The search doesn't read features.
        features: BTreeMap::new(),
        normal_features: BTreeMap::new(),
        edges: edges.into_iter().collect(),
    }
}

/// Searches for paths of every kind.
fn reports(edges: &[Edge], targets: &[usize], reach: Reach) -> BTreeMap<PackageIndex, Path> {
    reports_of_kinds(edges, targets, &ALL_KINDS, reach)
}

fn reports_of_kinds(
    edges: &[Edge],
    targets: &[usize],
    kinds: &[PathKind],
    reach: Reach,
) -> BTreeMap<PackageIndex, Path> {
    let targets: BTreeSet<PackageIndex> = targets.iter().copied().map(at).collect();
    let is_target = |package| targets.contains(&package);
    let resolution = resolution(edges.iter().copied());
    let deps = super::dependencies(&resolution);
    let steps = steps(&resolution, &deps, reach, |_| true);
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
            BTreeMap::from([(at(T), path(PathKind::Normal, &via_c))])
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
            BTreeMap::from([(at(T), path(PathKind::Normal, &via_a))])
        );
    }

    #[test]
    fn a_later_path_of_the_same_kind_on_the_other_platform_does_not_replace_the_shorter_one() {
        let short = [dev(on_target(S), on_target(T))];
        let long = [
            dev(on_target(S), on_target(A)),
            dev_only(build(on_target(A), on_host(T))),
        ];
        let edges = [&short[..], &long[..]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(at(T), path(PathKind::Dev, &short))])
        );
    }

    #[test]
    fn a_kind_closer_to_shipped_code_beats_a_shorter_path() {
        let build_path = [build(on_target(S), on_host(T))];
        let normal_path = [
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(B)),
            normal(on_target(B), on_target(T)),
        ];
        let edges = [&build_path[..], &normal_path[..]].concat();
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(at(T), path(PathKind::Normal, &normal_path))])
        );
    }

    /// Such as a package that's a dev-dependency of the source, and also a normal dependency of one
    /// of the source's other dependencies.
    #[test]
    fn a_package_reached_first_by_a_path_further_from_shipped_code_is_still_searched_through() {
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
            BTreeMap::from([(at(T), path(PathKind::Normal, &normal_path))])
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
            BTreeMap::from([(at(T), path(PathKind::Build, &build_path))])
        );
        assert_eq!(
            reports_of_kinds(&edges, &[T], &[PathKind::Dev], Reach::Transitive),
            BTreeMap::new()
        );
    }

    /// The kind of a path is the kind of its edge furthest from shipped code, as described on
    /// [`Path`], and edges into a proc macro are build edges, as described on
    /// [`EdgeKind::Build`](crate::graph::EdgeKind::Build).
    #[test]
    fn each_path_has_the_kind_of_its_edge_furthest_from_shipped_code() {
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
                "an edge into a proc macro",
                vec![build(on_target(S), on_host(T))],
                PathKind::Build,
            ),
            (
                "normal edges after a proc macro",
                vec![
                    build(on_target(S), on_host(A)),
                    normal(on_host(A), on_host(T)),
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
                BTreeMap::from([(at(T), path(kind, &edges))]),
                "{name}"
            );
        }
    }

    #[test]
    fn a_target_behind_another_is_reported() {
        let to_t = [normal(on_target(S), on_target(T))];
        let t_to_u = [normal(on_target(T), on_target(U))];
        let edges = [to_t, t_to_u].concat();
        assert_eq!(
            reports(&edges, &[T, U], Reach::Transitive),
            BTreeMap::from([
                (at(T), path(PathKind::Normal, &to_t)),
                (at(U), path(PathKind::Normal, &edges)),
            ])
        );
    }

    #[test]
    fn a_path_through_another_target_is_reported_if_it_is_shortest() {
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
                (at(T), path(PathKind::Normal, &to_t)),
                (at(U), path(PathKind::Normal, &[to_t, t_to_u].concat())),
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
            BTreeMap::from([(at(U), path(PathKind::Build, &one_hop_to_u))])
        );
    }

    /// Such as a dependency on an optional package, turned on only by the features of one of the
    /// source's dev-dependencies.
    #[test]
    fn a_dev_only_edge_after_the_first_hop_makes_a_dev_path() {
        let edges = [
            normal(on_target(S), on_target(A)),
            dev_only(normal(on_target(A), on_target(T))),
        ];
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(at(T), path(PathKind::Dev, &edges))])
        );
        let shipped = [PathKind::Normal, PathKind::Build];
        assert_eq!(
            reports_of_kinds(&edges, &[T], &shipped, Reach::Transitive),
            BTreeMap::new()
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
    fn a_path_back_to_the_source_is_reported() {
        // A dev-dependency of the source can depend on the source.
        let edges = [
            dev(on_target(S), on_target(A)),
            normal(on_target(A), on_target(S)),
        ];
        assert_eq!(
            reports(&edges, &[S], Reach::Transitive),
            BTreeMap::from([(at(S), path(PathKind::Dev, &edges))])
        );
    }

    #[test]
    fn a_path_ends_back_at_the_source() {
        // `T` is reached from the source directly, not through the source again.
        let edges = [
            dev(on_target(S), on_target(A)),
            normal(on_target(A), on_target(S)),
            normal(on_target(S), on_target(T)),
        ];
        assert_eq!(
            reports(&edges, &[T], Reach::Transitive),
            BTreeMap::from([(at(T), path(PathKind::Normal, &edges[2..]))])
        );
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
            BTreeMap::from([(at(T), path(PathKind::Normal, &to_t))])
        );
    }
}

/// Which packages bring each target in, as listed in a report's findings.
mod ways_in {
    use super::*;

    const S: usize = SOURCE;
    const M: usize = 1;
    const N: usize = 2;
    const A: usize = 3;
    const B: usize = 4;
    const T: usize = 5;
    const U: usize = 6;

    /// The workspace members besides the source, which is always one.
    const MEMBERS: [usize; 2] = [M, N];

    /// A way in to `target`: `member`'s dependency on `dependency`, by an edge of `kind`.
    type Way = (PackageIndex, PackageIndex, PackageIndex, EdgeKind);

    fn way(target: usize, member: usize, dependency: usize, kind: EdgeKind) -> Way {
        (at(target), at(member), at(dependency), kind)
    }

    /// Finds the ways in to `targets` for paths of `kinds`, in order.
    fn ways_of_kinds(
        edges: &[Edge],
        targets: &[usize],
        kinds: &[PathKind],
        reach: Reach,
    ) -> Vec<Way> {
        let targets: BTreeSet<PackageIndex> = targets.iter().copied().map(at).collect();
        let members: BTreeSet<PackageIndex> =
            [SOURCE].iter().chain(&MEMBERS).copied().map(at).collect();
        let is_target = |package| targets.contains(&package);
        let resolution = resolution(edges.iter().copied());
        let deps = super::super::dependencies(&resolution);
        let steps = steps(&resolution, &deps, reach, |_| true);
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
        // `M` is the target here, so it's a workspace member depending on a member.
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
    fn a_target_behind_another_has_the_same_way_in() {
        let edges = [
            normal(on_target(S), on_target(T)),
            normal(on_target(T), on_target(U)),
        ];
        assert_eq!(
            ways(&edges, &[T, U]),
            [
                way(T, S, T, EdgeKind::Normal),
                way(U, S, T, EdgeKind::Normal)
            ]
        );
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
    fn a_way_in_has_the_kind_of_its_edge_closest_to_shipped_code() {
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

mod folding {
    use super::*;
    use crate::analysis::check::search::search_rule;
    use crate::rule::Target;

    const S: usize = SOURCE;
    const A: usize = 1;
    const T: usize = 2;
    const U: usize = 3;
    const V: usize = 4;

    /// Finds each violation folded under another, as (target, violation it's folded under), for a
    /// transitive rule forbidding `forbidden` and with entries for `covered`.
    fn folded_of_kinds(
        edges: &[Edge],
        forbidden: &[usize],
        covered: &[usize],
        kinds: &[PathKind],
    ) -> Vec<(PackageIndex, PackageIndex)> {
        let target = |package: PackageIndex| {
            if let Some(index) = covered.iter().position(|&e| at(e) == package) {
                Target::Covered(index)
            } else if forbidden.iter().any(|&f| at(f) == package) {
                Target::Forbidden
            } else {
                Target::Unselected
            }
        };
        search_rule(
            &resolution(edges.iter().copied()),
            target,
            |package| package == at(SOURCE),
            |_, _| None,
            Reach::Transitive,
            &kinds.iter().copied().collect(),
        )
        .folded
        .into_iter()
        .collect()
    }

    fn folded(
        edges: &[Edge],
        forbidden: &[usize],
        covered: &[usize],
    ) -> Vec<(PackageIndex, PackageIndex)> {
        folded_of_kinds(edges, forbidden, covered, &ALL_KINDS)
    }

    #[test]
    fn a_violation_reached_only_through_another_is_folded_under_it() {
        let edges = [
            normal(on_target(S), on_target(U)),
            normal(on_target(U), on_target(T)),
        ];
        assert_eq!(folded(&edges, &[U, T], &[]), [(at(T), at(U))]);
    }

    #[test]
    fn a_violation_with_a_route_around_the_other_is_not_folded() {
        let edges = [
            normal(on_target(S), on_target(U)),
            normal(on_target(U), on_target(T)),
            normal(on_target(S), on_target(A)),
            normal(on_target(A), on_target(T)),
        ];
        assert_eq!(folded(&edges, &[U, T], &[]), []);
    }

    #[test]
    fn a_violation_is_folded_under_the_outermost_of_a_chain() {
        // `V` comes after `U` in package order, but it's the outermost.
        let edges = [
            normal(on_target(S), on_target(V)),
            normal(on_target(V), on_target(U)),
            normal(on_target(U), on_target(T)),
        ];
        assert_eq!(
            folded(&edges, &[U, V, T], &[]),
            [(at(T), at(V)), (at(U), at(V))]
        );
    }

    #[test]
    fn nothing_is_folded_under_a_package_with_an_entry() {
        let edges = [
            normal(on_target(S), on_target(U)),
            normal(on_target(U), on_target(T)),
        ];
        assert_eq!(folded(&edges, &[U, T], &[U]), []);
    }

    #[test]
    fn only_paths_of_the_rules_kinds_can_route_around() {
        // A dev path to `T` routes around `U` only when the rule checks dev paths.
        let edges = [
            normal(on_target(S), on_target(U)),
            normal(on_target(U), on_target(T)),
            dev(on_target(S), on_target(T)),
        ];
        assert_eq!(folded(&edges, &[U, T], &[]), []);
        assert_eq!(
            folded_of_kinds(&edges, &[U, T], &[], &[PathKind::Normal, PathKind::Build]),
            [(at(T), at(U))]
        );
    }

    #[test]
    fn a_violation_is_folded_only_under_a_violating_path_to_the_other() {
        // Every build path to `T` goes through `U`, but `S → U → T` reaches `U` by a normal path.
        // A build-only rule doesn't check that, so removing the way in to `U` through `A` leaves
        // `T`.
        let edges = [
            normal(on_target(S), on_target(U)),
            build(on_target(S), on_host(A)),
            normal(on_host(A), on_host(U)),
            build(on_target(U), on_host(T)),
            build(on_host(U), on_host(T)),
        ];
        assert_eq!(
            folded_of_kinds(&edges, &[U, T], &[], &[PathKind::Build]),
            []
        );
        assert_eq!(folded(&edges, &[U, T], &[]), [(at(T), at(U))]);
    }
}

mod properties {
    use super::*;

    mod model;

    /// The most packages in a generated resolution. Small graphs still have every shape of path,
    /// and failures shrink to something readable.
    const MAX_PACKAGES: usize = 8;

    /// A search to run: a resolution, and the arguments to search it with.
    #[derive(Debug, Clone)]
    struct Scenario {
        edges: BTreeSet<Edge>,
        targets: BTreeSet<PackageIndex>,
        /// The workspace members, which always include the source.
        members: BTreeSet<PackageIndex>,
        kinds: BTreeSet<PathKind>,
        reach: Reach,
        /// The platform the source is built for: the host if it's a proc macro.
        platform: Platform,
    }

    impl Scenario {
        /// Returns the node the search starts from.
        fn source(&self) -> Node {
            on(SOURCE, self.platform)
        }

        fn is_target(&self, package: PackageIndex) -> bool {
            self.targets.contains(&package)
        }

        fn steps(&self) -> Vec<Step> {
            let resolution = resolution_on(self.platform, self.edges.iter().copied());
            let deps = super::super::dependencies(&resolution);
            steps(&resolution, &deps, self.reach, |_| true)
        }

        fn search(&self) -> BTreeMap<PackageIndex, Path> {
            search(
                &self.steps(),
                |package| self.is_target(package),
                &self.kinds,
            )
        }

        fn ways_in(&self) -> BTreeMap<PackageIndex, WaysIn> {
            ways_in(
                &self.steps(),
                |package| self.is_target(package),
                |package| self.members.contains(&package),
                &self.kinds,
            )
        }
    }

    /// The edges possible in a resolution from Cargo, as described on
    /// [`EdgeKind`](crate::graph::EdgeKind) and [`Platform`](crate::graph::Platform).
    #[derive(Debug, Clone, Copy)]
    enum Shape {
        /// A normal dependency.
        Normal,
        /// A dev-dependency, which only the source package has.
        Dev,
        /// A build dependency, or a normal dependency on a proc macro, which runs on the host.
        Build,
        /// A dev-dependency on a proc macro, which only the source package has.
        DevProcMacro,
        /// A normal dependency of a package on the host.
        NormalOnHost,
        /// A build dependency of a package on the host.
        BuildOnHost,
    }

    const SHAPES: [Shape; 6] = [
        Shape::Normal,
        Shape::Dev,
        Shape::Build,
        Shape::DevProcMacro,
        Shape::NormalOnHost,
        Shape::BuildOnHost,
    ];

    /// Returns a node of package `index` on `platform`.
    fn on(index: usize, platform: Platform) -> Node {
        match platform {
            Platform::Target => on_target(index),
            Platform::Host => on_host(index),
        }
    }

    /// Returns an edge of `shape` from package `from` to package `to`, for a source built for
    /// `platform`, or `None` if Cargo can't produce it.
    ///
    /// Cargo allows a cycle only through a dev-dependency, so other than a dev edge, or one back
    /// into the source, an edge goes from a lower-numbered package to a higher one, and no package
    /// depends on itself. That still gives every acyclic graph, with its packages numbered in
    /// order. An edge can't go into the source built for the other platform, which would be a cycle
    /// through a build dependency or a proc macro.
    fn edge(shape: Shape, from: usize, to: usize, platform: Platform) -> Option<Edge> {
        let source = on(SOURCE, platform);
        let edge = match shape {
            Shape::Normal => normal(on_target(from), on_target(to)),
            // A proc macro's dev-dependencies are built for the host, like the proc macro.
            Shape::Dev => dev(source, on(to, platform)),
            Shape::Build => build(on_target(from), on_host(to)),
            Shape::DevProcMacro => dev(source, on_host(to)),
            Shape::NormalOnHost => normal(on_host(from), on_host(to)),
            Shape::BuildOnHost => build(on_host(from), on_host(to)),
        };
        let other_source = match platform {
            Platform::Target => on_host(SOURCE),
            Platform::Host => on_target(SOURCE),
        };
        let acyclic = edge.kind == EdgeKind::Dev || to == SOURCE || from < to;
        let well_formed = acyclic && edge.from != edge.to && edge.to != other_source;
        well_formed.then_some(edge)
    }

    /// Searches of well-formed resolutions: any edges possible in a resolution, including cycles
    /// back to the source, from a source built for either platform. Any package can be a target,
    /// including the source, and any can be a workspace member besides the source, which always is
    /// one. The search can use any non-empty set of kinds, with either reach.
    fn scenarios() -> impl Strategy<Value = Scenario> {
        (2..=MAX_PACKAGES)
            .prop_flat_map(|packages| {
                (
                    proptest::collection::vec(
                        (
                            select(SHAPES.to_vec()),
                            0..packages,
                            0..packages,
                            any::<bool>(),
                        ),
                        0..=packages * 3,
                    ),
                    subsequence((0..packages).collect::<Vec<_>>(), 0..=packages),
                    subsequence((1..packages).collect::<Vec<_>>(), 0..packages),
                    subsequence(ALL_KINDS.to_vec(), 1..=ALL_KINDS.len()),
                    select(vec![Reach::Direct, Reach::Transitive]),
                    select(vec![Platform::Target, Platform::Host]),
                )
            })
            .prop_map(
                |(edges, targets, members, kinds, reach, platform)| Scenario {
                    // Keyed without `dev_only`, since an edge is either in the normal build or not.
                    edges: edges
                        .into_iter()
                        .filter_map(|(shape, from, to, in_dev_only)| {
                            let edge = edge(shape, from, to, platform)?;
                            let key = (edge.from, edge.to, edge.kind);
                            Some((key, if in_dev_only { dev_only(edge) } else { edge }))
                        })
                        .collect::<BTreeMap<_, _>>()
                        .into_values()
                        .collect(),
                    targets: targets.into_iter().map(at).collect(),
                    members: [SOURCE].into_iter().chain(members).map(at).collect(),
                    kinds: kinds.into_iter().collect(),
                    reach,
                    platform,
                },
            )
    }

    /// Returns the nodes a path visits, in order, starting with the source.
    fn nodes(path: &Path) -> Vec<Node> {
        let first = path.edges.first().map(|edge| edge.from);
        first
            .into_iter()
            .chain(path.edges.iter().map(|edge| edge.to))
            .collect()
    }

    proptest! {
        /// Property 1: each path starts at the source, ends at the target it's reported for, and is
        /// made of the resolution's edges, joined end to end. A direct search's paths are a single
        /// edge.
        #[test]
        fn each_path_is_made_of_edges_from_the_source_to_its_target(scenario in scenarios()) {
            for (target, path) in scenario.search() {
                prop_assert_eq!(path.edges.first().map(|edge| edge.from), Some(scenario.source()));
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

        /// Property 2: no path visits a node twice, except that it can end back at the source.
        #[test]
        fn no_path_visits_a_node_twice(scenario in scenarios()) {
            for path in scenario.search().values() {
                let mut nodes = nodes(path);
                if nodes.last() == Some(&scenario.source()) {
                    nodes.pop();
                }
                let distinct: BTreeSet<_> = nodes.iter().collect();
                prop_assert_eq!(distinct.len(), nodes.len(), "{:?} has a cycle", path);
            }
        }

        /// Property 3: a dev edge can only be the first edge of a path.
        #[test]
        fn dev_edges_are_only_first(scenario in scenarios()) {
            for path in scenario.search().values() {
                prop_assert!(
                    path.edges[1..].iter().all(|edge| edge.kind != EdgeKind::Dev),
                    "{path:?} has a dev edge after the first"
                );
            }
        }

        /// Property 4: each path has the kind of its edge furthest from shipped code, and that
        /// kind is one of the kinds searched for.
        #[test]
        fn each_path_has_the_kind_of_its_edges(scenario in scenarios()) {
            for path in scenario.search().values() {
                let furthest_from_shipped =
                    path.edges.iter().map(PathKind::of_edge).max();
                prop_assert_eq!(Some(path.kind), furthest_from_shipped);
                prop_assert!(
                    scenario.kinds.contains(&path.kind),
                    "{path:?} is reported, but {:?} paths weren't searched for",
                    path.kind
                );
            }
        }

        /// Property 5: a normal edge from the source straight to a target is the path reported
        /// for it, whatever other paths there are, when searching for normal paths.
        #[test]
        fn a_normal_edge_from_the_source_is_reported(
            mut scenario in scenarios(),
            target in 1..MAX_PACKAGES,
        ) {
            // Made a target, and normal paths searched for, rather than discarding scenarios
            // where they aren't, which would discard about half of them.
            scenario.targets.insert(at(target));
            scenario.kinds.insert(PathKind::Normal);
            let shortcut = normal(scenario.source(), on(target, scenario.platform));
            scenario.edges.remove(&dev_only(shortcut));
            scenario.edges.insert(shortcut);
            prop_assert_eq!(
                scenario.search().remove(&at(target)),
                Some(path(PathKind::Normal, &[shortcut]))
            );
        }

        /// Property 6: a target has ways in exactly when a path to it is reported, so a report
        /// never lists ways in to a target it doesn't report, or reports a target with none.
        #[test]
        fn a_target_has_ways_in_exactly_when_it_is_reported(scenario in scenarios()) {
            let reported: BTreeSet<PackageIndex> = scenario.search().into_keys().collect();
            let ways_in = scenario.ways_in();
            let brought_in: BTreeSet<PackageIndex> = ways_in.keys().copied().collect();
            prop_assert_eq!(reported, brought_in);
            for (target, ways) in ways_in {
                prop_assert!(!ways.is_empty(), "{target:?} has an empty set of ways in");
            }
        }

        /// Property 7: each edge of a reported path from a workspace member, to a package outside
        /// the workspace or to the target, is one of the target's ways in. So a reported path
        /// leaves the workspace by a listed way in.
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

        /// Property 8: removing every way in to a target leaves no forbidden path to it, as a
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
                    platform: scenario.platform,
                };
                prop_assert!(
                    !without.search().contains_key(&target),
                    "{target:?} is still reported without its ways in {ways:?}"
                );
            }
        }
    }
}
