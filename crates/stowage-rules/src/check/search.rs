//! The search for paths from a source crate to the targets of a rule, and for the ways each target
//! is brought in.

#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::graph::{Edge, EdgeKind, Node, PackageId, Resolution};
use crate::rule::{PathKind, Reach, Target};

/// A path of dependencies from a source crate to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Path {
    /// In order from the source crate. Never empty.
    pub(super) edges: Vec<Edge>,
    /// The kind of the path's least serious edge: any build edge makes it a build path, and a dev
    /// first edge makes it a dev path.
    pub(super) kind: PathKind,
}

/// What a search of one source crate's resolution finds for a rule.
#[derive(Debug, Default)]
pub(super) struct RuleSearch {
    /// The path to report for each forbidden target reached by a path of a kind checked by the
    /// rule, as found by [`search`].
    pub(super) violations: BTreeMap<PackageId, Path>,
    /// The ways in to each target of `violations`, as found by [`ways_in`].
    pub(super) ways_in: BTreeMap<PackageId, WaysIn>,
    /// The indexes of the rule's exceptions for a target which would otherwise be a violation.
    pub(super) used: BTreeSet<usize>,
    /// Each target of `violations` folded under another, as found by [`folded`]: removing the
    /// other removes it too.
    pub(super) folded: BTreeMap<PackageId, PackageId>,
}

/// Searches the resolution of a source crate for violations of a rule, and for the exceptions
/// which are used. `target` says what each crate is to the rule, for this source, and
/// `is_member` whether a crate is a workspace member.
///
/// # What a violation is
///
/// A path is a sequence of edges from the source crate `S` through its resolution, with no node
/// twice, except that it can end back at `S`. Its kind is dev if it starts with a dev edge,
/// otherwise build if it has a build edge, otherwise normal. A crate `T` is forbidden if it's a
/// [`Target::Forbidden`], so a crate with an exception isn't, and `T` may be `S` itself.
///
/// - A path to `T` violates the rule if `T` is forbidden, the path's kind is in `kinds`, and the
///   path is a single edge if `reach` is direct.
/// - `T` is a violation if any path to it violates the rule. The path reported is the shortest of
///   the most serious kind.
/// - An exception for `T` is used if a path to `T` would violate the rule without it.
///
/// A path goes on through forbidden crates, so every forbidden crate reached is reported, not
/// only the first on each path. That way an exception removes only its own violation, and
/// forbidding another crate or checking another kind of path never removes one.
pub(super) fn search_rule(
    resolution: &Resolution,
    target: impl Fn(PackageId) -> Target,
    is_member: impl Fn(PackageId) -> bool,
    reach: Reach,
    kinds: &BTreeSet<PathKind>,
) -> RuleSearch {
    let forbidden = |package| target(package) == Target::Forbidden;
    let steps = steps(resolution, reach);
    // Excepted targets are reported too, to find the exceptions which are used.
    let paths = search(
        &steps,
        |package| target(package) != Target::Unselected,
        kinds,
    );
    let mut found = RuleSearch {
        ways_in: ways_in(&steps, forbidden, is_member, kinds),
        ..RuleSearch::default()
    };
    for (package, path) in paths {
        match target(package) {
            Target::Forbidden => {
                found.violations.insert(package, path);
            }
            Target::Excepted(index) => {
                found.used.insert(index);
            }
            Target::Unselected => unreachable!("only selected targets are reported"),
        }
    }
    let violations: BTreeSet<PackageId> = found.violations.keys().copied().collect();
    found.folded = folded(&steps, &violations, kinds);
    found
}

/// A state of the search over a resolution: a node, and the kind of the path to it. The start has
/// no path kind yet.
type State = (Node, Option<PathKind>);

/// A step of the search: from one state, along an edge, to the next.
type Step = (State, Edge, State);

/// Every step of a breadth-first search from the source crate of `resolution`, in the order found.
///
/// The search starts from the source crate on the platform it's built for, and follows its own
/// dependencies for a direct reach, or dependencies through any number of crates for a transitive
/// one.
///
/// - Dev edges are followed only on the first hop.
/// - A path back to the source crate ends there, so the source can be a target of its own rule.
///
/// It searches (node, path kind) states, so that a node reached by a less serious path is still
/// searched through by a more serious one. Each state is searched once, but every step into it is
/// kept. States are searched in the order they're found, and each node's edges followed in order,
/// so the first step into each state ends the shortest path to it, of the first edges.
fn steps(resolution: &Resolution, reach: Reach) -> Vec<Step> {
    let mut dependencies: BTreeMap<Node, Vec<Edge>> = BTreeMap::new();
    // The edges are a sorted set, so each node's edges are in order too.
    for edge in &resolution.edges {
        dependencies.entry(edge.from).or_default().push(*edge);
    }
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
        for edge in dependencies.get(&node).into_iter().flatten() {
            let first_hop = kind.is_none();
            if edge.kind == EdgeKind::Dev && !first_hop {
                continue;
            }
            let next_kind =
                kind.map_or(path_kind(edge.kind), |kind| kind.max(path_kind(edge.kind)));
            let next = (edge.to, Some(next_kind));
            steps.push((state, *edge, next));
            // Anything reached through the source again is also reached from the start, by a
            // shorter path of a kind at least as serious.
            let back_to_source = edge.to.package == resolution.source;
            if !back_to_source && reach == Reach::Transitive && seen.insert(next) {
                queue.push_back(next);
            }
        }
    }
    steps
}

/// The path to report for each target reached by `steps`, as found by [`steps`].
///
/// Only paths whose kind is in `kinds` are reported. For each target, the path reported is the
/// shortest of the most serious kind. Of equally short paths, the one whose sequence of edges comes
/// first, in the order of [`Edge`], is reported.
fn search(
    steps: &[Step],
    is_target: impl Fn(PackageId) -> bool,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageId, Path> {
    // The first step into each state, which ends the first path to it.
    let mut first_steps: BTreeMap<State, (State, Edge)> = BTreeMap::new();
    let mut reported: BTreeMap<PackageId, Path> = BTreeMap::new();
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

/// The edges of the first path to `state`, by following `first_steps` back to the start.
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

/// Keeps `path` as the path reported for `target` if there's none yet, or if it's more serious
/// than the one reported so far. [`search`] finds paths in order of length, then of their edges,
/// so a later path of the same kind is never the one to report.
fn report(reported: &mut BTreeMap<PackageId, Path>, target: PackageId, path: Path) {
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

/// The ways in to one target, as described on [`WayIn`](super::WayIn): each (member, dependency)
/// pair, with the most serious kind of the member's edges to the dependency on forbidden paths.
type WaysIn = BTreeMap<(PackageId, PackageId), EdgeKind>;

/// The ways in to each target reached by a forbidden path, as described on
/// [`WayIn`](super::WayIn). `is_member` says whether a package is a workspace member.
///
/// It considers every path found by [`steps`] whose kind is in `kinds`, not just the one reported
/// for each target by [`search`].
fn ways_in(
    steps: &[Step],
    is_target: impl Fn(PackageId) -> bool,
    is_member: impl Fn(PackageId) -> bool,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageId, WaysIn> {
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

    let targets: BTreeSet<PackageId> = ends.iter().map(|(node, _)| node.package).collect();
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
        for (_, edge, to) in steps {
            let (from, dependency) = (edge.from.package, edge.to.package);
            let way_in = is_member(from) && (!is_member(dependency) || dependency == target);
            // `leading` holds only states on a forbidden path to this target, so a step into
            // one of them brings this target in, even through another target.
            if way_in && leading.contains(to) {
                ways.entry((from, dependency))
                    .and_modify(|kind: &mut EdgeKind| *kind = (*kind).min(edge.kind))
                    .or_insert(edge.kind);
            }
        }
        found.insert(target, ways);
    }
    found
}

/// Each of `violations` folded under another: `T` is folded under `U` if `U` is another of
/// `violations`, and every path to `T` found by [`steps`] whose kind is in `kinds` goes through
/// `U`. Of several such `U`, `T` is folded under the first, in package order, which isn't folded
/// itself: the outermost.
fn folded(
    steps: &[Step],
    violations: &BTreeSet<PackageId>,
    kinds: &BTreeSet<PathKind>,
) -> BTreeMap<PackageId, PackageId> {
    // A violation can only be folded under another.
    let Some(&(start, _, _)) = steps.first().filter(|_| violations.len() > 1) else {
        return BTreeMap::new();
    };
    let violations: Vec<PackageId> = violations.iter().copied().collect();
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
        if let Some(index) = index(state.0.package).filter(|_| state != start) {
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

    /// The indexes in the set, in order.
    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().enumerate().flat_map(|(word_index, &word)| {
            (0..64)
                .filter(move |bit| word & (1 << bit) != 0)
                .map(move |bit| word_index * 64 + bit)
        })
    }
}

/// The kind of a path made of just one edge of `kind`.
pub(super) fn path_kind(kind: EdgeKind) -> PathKind {
    match kind {
        EdgeKind::Normal => PathKind::Normal,
        EdgeKind::Build => PathKind::Build,
        EdgeKind::Dev => PathKind::Dev,
    }
}
