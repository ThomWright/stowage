//! The search for paths from a source package to the targets of a rule, and for the ways each
//! target is brought in.

#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::graph::{Edge, EdgeKind, Node, PackageIndex, Resolution};
use crate::rule::{PathKind, Reach, Target};

/// A path of dependencies from a source package to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Path {
    /// In order from the source package. Never empty.
    pub(crate) edges: Vec<Edge>,
    /// The kind of the path's edge furthest from shipped code: any build edge makes it a build
    /// path, and any edge only in the dev build makes it a dev path.
    pub(crate) kind: PathKind,
}

/// What a search of one source package's resolution finds for a rule.
#[derive(Debug, Default)]
pub(in crate::analysis) struct RuleSearch {
    /// The path to report for each forbidden target reached by a path of a kind checked by the
    /// rule, as found by [`search`].
    pub(in crate::analysis) violations: BTreeMap<PackageIndex, Path>,
    /// The ways in to each target of `violations`, as found by [`ways_in`].
    pub(in crate::analysis) ways_in: BTreeMap<PackageIndex, WaysIn>,
    /// The indexes of the rule's entries for a target which would otherwise be a violation, or for a
    /// way in on a path which would otherwise violate the rule.
    pub(in crate::analysis) used: BTreeSet<usize>,
    /// Each target of `violations` folded under another, as found by [`folded`]: removing the
    /// other removes it too.
    pub(in crate::analysis) folded: BTreeMap<PackageIndex, PackageIndex>,
}

/// Searches the resolution of a source package for violations of a rule, and for the entries
/// which are used. `target` says what each package is to the rule, for this source, and
/// `is_member` whether a package is a workspace member. `known_way_in` returns the index of the
/// entry for a workspace member bringing in a target, if the rule has one.
///
/// # What a violation is
///
/// A path is a sequence of edges from the source package `S` through its resolution, with no node
/// twice, except that it can end back at `S`. Its kind is dev if it has an edge which is
/// [only in the dev build](Edge::dev_only), otherwise build if it has a build edge, otherwise
/// normal. A package `T` is forbidden if it's a
/// [`Target::Forbidden`], so a package with an entry isn't, and `T` may be `S` itself.
///
/// - A path to `T` violates the rule if `T` is forbidden, the path's kind is in `kinds`, and the
///   path is a single edge if `reach` is direct. It doesn't if one of its edges is a
///   [way in](WaysIn) to `T` from a workspace member with an entry for bringing `T` in.
/// - `T` is a violation if any path to it violates the rule. The path reported is the shortest of
///   the kind closest to shipped code.
/// - An entry for `T` is used if a path to `T` would violate the rule without it. An entry for a
///   way in is used if a path through it would violate the rule without any.
///
/// A path goes on through forbidden packages, so every forbidden package reached is reported, not
/// only the first on each path. That way an entry removes only its own violation, and
/// forbidding another package or checking another kind of path never removes one.
pub(in crate::analysis) fn search_rule(
    resolution: &Resolution,
    target: impl Fn(PackageIndex) -> Target,
    is_member: impl Fn(PackageIndex) -> bool,
    known_way_in: impl Fn(PackageIndex, PackageIndex) -> Option<usize>,
    reach: Reach,
    kinds: &BTreeSet<PathKind>,
) -> RuleSearch {
    // Most rules pass, and looking for a target is much faster than following every path.
    let has_target = resolution
        .edges
        .iter()
        .any(|edge| target(edge.to.package) != Target::Unselected);
    if !has_target {
        return RuleSearch::default();
    }
    let dependencies = dependencies(resolution);
    let forbidden = |package| target(package) == Target::Forbidden;
    let all_steps = steps(resolution, &dependencies, reach, |_| true);
    // Covered targets are reported too, to find the entries which are used.
    let paths = search(
        &all_steps,
        |package| target(package) != Target::Unselected,
        kinds,
    );
    let mut found = RuleSearch {
        ways_in: ways_in(&all_steps, forbidden, &is_member, kinds),
        ..RuleSearch::default()
    };
    for (package, path) in paths {
        match target(package) {
            Target::Forbidden => {
                found.violations.insert(package, path);
            }
            Target::Covered(index) => {
                found.used.insert(index);
            }
            Target::Unselected => unreachable!("only selected targets are reported"),
        }
    }
    for (target, ways) in std::mem::take(&mut found.ways_in) {
        let known: BTreeSet<usize> = ways
            .keys()
            .filter_map(|&(member, _)| known_way_in(member, target))
            .collect();
        if known.is_empty() {
            found.ways_in.insert(target, ways);
            continue;
        }
        found.used.extend(known);
        // What's left once the known ways in to this target are removed. They may be on paths to
        // other targets too, so each target is searched for on its own.
        let steps = steps(resolution, &dependencies, reach, |edge| {
            !(is_way_in(edge, target, &is_member)
                && known_way_in(edge.from.package, target).is_some())
        });
        let is_target = |package| package == target;
        found.violations.remove(&target);
        found.violations.extend(search(&steps, is_target, kinds));
        found
            .ways_in
            .extend(ways_in(&steps, is_target, &is_member, kinds));
    }
    let violations: BTreeSet<PackageIndex> = found.violations.keys().copied().collect();
    // Found from every step, so a target with a known way in around another isn't folded under it.
    found.folded = folded(&all_steps, &violations, kinds);
    found
}

/// A state of the search over a resolution: a node, and the kind of the path to it. The start has
/// no path kind yet.
type State = (Node, Option<PathKind>);

/// A step of the search: from one state, along an edge, to the next.
type Step = (State, Edge, State);

/// Groups `resolution`'s edges by their `from` node, preserving edge order.
fn dependencies(resolution: &Resolution) -> BTreeMap<Node, Vec<Edge>> {
    let mut dependencies: BTreeMap<Node, Vec<Edge>> = BTreeMap::new();
    // The edges are a sorted set, so each node's edges are in order too.
    for edge in &resolution.edges {
        dependencies.entry(edge.from).or_default().push(*edge);
    }
    dependencies
}

/// Returns every step of a breadth-first search from the source package of `resolution`, in the
/// order found, along the edges for which `follow` returns true.
///
/// The search starts from the source package on the platform it's built for, and follows its own
/// dependencies for a direct reach, or dependencies through any number of packages for a transitive
/// one.
///
/// - Dev edges are followed only on the first hop.
/// - A path back to the source package ends there, so the source can be a target of its own rule.
///
/// It searches (node, path kind) states, so that a node reached by a path further from shipped code
/// is still searched through by one closer to it. Each state is searched once, but every step into
/// it is kept. States are searched in the order they're found, and each node's edges followed in
/// order, so the first step into each state ends the shortest path to it, of the first edges.
fn steps(
    resolution: &Resolution,
    dependencies: &BTreeMap<Node, Vec<Edge>>,
    reach: Reach,
    follow: impl Fn(&Edge) -> bool,
) -> Vec<Step> {
    let start: State = (
        Node {
            package: resolution.source,
            platform: resolution.platform,
        },
        None,
    );
    let mut steps = Vec::new();
    let mut seen = BTreeSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some(state) = queue.pop_front() {
        let (node, kind) = state;
        for edge in dependencies
            .get(&node)
            .into_iter()
            .flatten()
            .filter(|edge| follow(edge))
        {
            let first_hop = kind.is_none();
            if edge.kind == EdgeKind::Dev && !first_hop {
                continue;
            }
            let next_kind = kind.map_or(PathKind::of_edge(edge), |kind| {
                kind.max(PathKind::of_edge(edge))
            });
            let next = (edge.to, Some(next_kind));
            steps.push((state, *edge, next));
            // Anything reached through the source again is also reached from the start, by a
            // shorter path of a kind at least as close to shipped code.
            let back_to_source = edge.to.package == resolution.source;
            if !back_to_source && reach == Reach::Transitive && seen.insert(next) {
                queue.push_back(next);
            }
        }
    }
    steps
}

/// Finds the path to report for each target reached by `steps`, as found by [`steps`].
///
/// Only paths whose kind is in `kinds` are reported. For each target, the path reported is the
/// shortest of the kind closest to shipped code. Of equally short paths, the one whose sequence of
/// edges comes first, in the order of [`Edge`], is reported.
fn search(
    steps: &[Step],
    is_target: impl Fn(PackageIndex) -> bool,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageIndex, Path> {
    // The first step into each state, which ends the first path to it.
    let mut first_steps: BTreeMap<State, (State, Edge)> = BTreeMap::new();
    let mut reported: BTreeMap<PackageIndex, Path> = BTreeMap::new();
    for &(from, edge, to) in steps {
        if first_steps.contains_key(&to) {
            continue;
        }
        first_steps.insert(to, (from, edge));
        let (node, kind) = to;
        if let Some(kind) = kind.filter(|kind| is_target(node.package) && kinds.contains(kind)) {
            let path = Path {
                edges: path_to(&first_steps, to),
                kind,
            };
            report(&mut reported, node.package, path);
        }
    }
    reported
}

/// Returns the edges of the first path to `state`, by following `first_steps` back to the start.
fn path_to(first_steps: &BTreeMap<State, (State, Edge)>, state: State) -> Vec<Edge> {
    let mut edges = Vec::new();
    let mut state = state;
    while let Some(&(from, edge)) = first_steps.get(&state) {
        edges.push(edge);
        state = from;
    }
    edges.reverse();
    edges
}

/// Keeps `path` as the path reported for `target` if there's none yet, or if its kind is closer to
/// shipped code than that of the one reported so far. [`search`] finds paths in order of length,
/// then of their edges, so a later path of the same kind is never the one to report.
fn report(reported: &mut BTreeMap<PackageIndex, Path>, target: PackageIndex, path: Path) {
    match reported.entry(target) {
        Entry::Vacant(entry) => {
            entry.insert(path);
        }
        Entry::Occupied(mut entry) => {
            if path.kind < entry.get().kind {
                entry.insert(path);
            }
        }
    }
}

/// The ways in to one target: each edge on a forbidden path from the source to the target, from a
/// workspace member to the target or to a package outside the workspace, as a (member, dependency)
/// pair. Each has the kind closest to shipped code, of the member's edges to the dependency on
/// forbidden paths.
pub(crate) type WaysIn = BTreeMap<(PackageIndex, PackageIndex), EdgeKind>;

/// Returns whether `edge` is a way in to `target`, if it's on a forbidden path to it, as described
/// on [`WaysIn`].
fn is_way_in(edge: &Edge, target: PackageIndex, is_member: impl Fn(PackageIndex) -> bool) -> bool {
    let (from, dependency) = (edge.from.package, edge.to.package);
    is_member(from) && (!is_member(dependency) || dependency == target)
}

/// Finds the ways in to each target reached by a forbidden path, as described on [`WaysIn`].
/// `is_member` says whether a package is a workspace member.
///
/// It considers every path found by [`steps`] whose kind is in `kinds`, not just the one reported
/// for each target by [`search`].
fn ways_in(
    steps: &[Step],
    is_target: impl Fn(PackageIndex) -> bool,
    is_member: impl Fn(PackageIndex) -> bool,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageIndex, WaysIn> {
    // The ends of forbidden paths, and the steps into each state, to work back from them.
    let ends: BTreeSet<State> = steps
        .iter()
        .map(|(_, _, to)| *to)
        .filter(|(node, kind)| {
            is_target(node.package) && kind.is_some_and(|kind| kinds.contains(&kind))
        })
        .collect();
    let mut steps_into: BTreeMap<State, Vec<State>> = BTreeMap::new();
    for (from, _, to) in steps {
        steps_into.entry(*to).or_default().push(*from);
    }

    let member_steps: Vec<&Step> = steps
        .iter()
        .filter(|(_, edge, _)| is_member(edge.from.package))
        .collect();
    let targets: BTreeSet<PackageIndex> = ends.iter().map(|(node, _)| node.package).collect();
    let mut found = BTreeMap::new();
    for target in targets {
        // The states from which a forbidden path continues to the target.
        let mut leading: BTreeSet<State> = ends
            .iter()
            .filter(|(node, _)| node.package == target)
            .copied()
            .collect();
        let mut queue: VecDeque<State> = leading.iter().copied().collect();
        while let Some(state) = queue.pop_front() {
            for from in steps_into.get(&state).into_iter().flatten() {
                if leading.insert(*from) {
                    queue.push_back(*from);
                }
            }
        }
        let mut ways = WaysIn::new();
        for &(_, edge, to) in &member_steps {
            // `leading` holds only states on a forbidden path to this target, so a step into
            // one of them brings this target in, even through another target.
            if is_way_in(edge, target, &is_member) && leading.contains(to) {
                ways.entry((edge.from.package, edge.to.package))
                    .and_modify(|kind: &mut EdgeKind| *kind = (*kind).min(edge.kind))
                    .or_insert(edge.kind);
            }
        }
        found.insert(target, ways);
    }
    found
}

/// Finds each of `violations` folded under another: `T` is folded under `U` if `U` is another of
/// `violations`, and every path to `T` found by [`steps`] whose kind is in `kinds` goes through
/// `U`, along a path to `U` whose kind is in `kinds` too. Of several such `U`, `T` is folded under
/// the first, in package order, which isn't folded itself: the outermost.
fn folded(
    steps: &[Step],
    violations: &BTreeSet<PackageIndex>,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageIndex, PackageIndex> {
    // A violation can only be folded under another.
    let Some(&(start, _, _)) = steps.first().filter(|_| violations.len() > 1) else {
        return BTreeMap::new();
    };
    let violations: Vec<PackageIndex> = violations.iter().copied().collect();
    let index = |package| violations.binary_search(&package).ok();
    // The steps out of each state, and the states in an order where each comes after every state
    // with a step into it, so one pass over them is enough. Steps only go back to the source, from
    // which the search goes no further, so there's always such an order.
    let mut steps_out: BTreeMap<State, Vec<State>> = BTreeMap::new();
    let mut steps_in: BTreeMap<State, usize> = BTreeMap::new();
    for &(from, _, to) in steps {
        steps_out.entry(from).or_default().push(to);
        *steps_in.entry(to).or_default() += 1;
    }
    let mut order = Vec::new();
    let mut ready = VecDeque::from([start]);
    while let Some(state) = ready.pop_front() {
        order.push(state);
        for to in steps_out.get(&state).into_iter().flatten() {
            if let Some(left) = steps_in.get_mut(to) {
                *left -= 1;
                if *left == 0 {
                    ready.push_back(*to);
                }
            }
        }
    }
    // The violations on every path to each state, before the state itself, as sets of indexes into
    // `violations`.
    let mut on_every_path: BTreeMap<State, Violations> =
        BTreeMap::from([(start, Violations::none(violations.len()))]);
    for state in order {
        let Some(before) = on_every_path.get(&state) else {
            continue;
        };
        let mut through = before.clone();
        // A violation is on the way only along a path the rule checks, since only those paths
        // have ways in which the report lists.
        let checked = state.1.is_some_and(|kind| kinds.contains(&kind));
        if let Some(index) = index(state.0.package).filter(|_| checked) {
            through.insert(index);
        }
        for to in steps_out.get(&state).into_iter().flatten() {
            match on_every_path.entry(*to) {
                Entry::Vacant(entry) => {
                    entry.insert(through.clone());
                }
                Entry::Occupied(mut entry) => entry.get_mut().keep_only(&through),
            }
        }
    }
    // The other violations on every violating path to each violation.
    let mut under: BTreeMap<usize, Violations> = BTreeMap::new();
    for (&(node, kind), through) in &on_every_path {
        let violating = kind.is_some_and(|kind| kinds.contains(&kind));
        let Some(target) = index(node.package).filter(|_| violating) else {
            continue;
        };
        let mut through = through.clone();
        through.remove(target);
        match under.entry(target) {
            Entry::Vacant(entry) => {
                entry.insert(through);
            }
            Entry::Occupied(mut entry) => entry.get_mut().keep_only(&through),
        }
    }
    under
        .iter()
        .filter_map(|(&target, candidates)| {
            let outermost = candidates
                .iter()
                .find(|candidate| under.get(candidate).is_some_and(Violations::is_empty))?;
            Some((violations[target], violations[outermost]))
        })
        .collect()
}

/// A set of indexes into a list of violations, as a bitset.
#[derive(Clone)]
struct Violations(Vec<u64>);

impl Violations {
    fn none(len: usize) -> Self {
        Violations(vec![0; len.div_ceil(64)])
    }

    fn insert(&mut self, index: usize) {
        self.0[index / 64] |= 1 << (index % 64);
    }

    fn remove(&mut self, index: usize) {
        self.0[index / 64] &= !(1 << (index % 64));
    }

    /// Removes every index not in `other`.
    fn keep_only(&mut self, other: &Violations) {
        for (word, other) in self.0.iter_mut().zip(&other.0) {
            *word &= other;
        }
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|&word| word == 0)
    }

    /// Returns the indexes in the set, in order.
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(word_index, &word)| {
            (0..64)
                .filter(move |bit| word & (1 << bit) != 0)
                .map(move |bit| word_index * 64 + bit)
        })
    }
}
