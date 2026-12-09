//! Checking a config's rules against a workspace's dependency graph.

#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use crate::config::ConfigWarning;
use crate::graph::{Edge, EdgeKind, Graph, Node, Package, PackageId, Platform, Resolution};
use crate::group::Groups;
use crate::rule::{PathKind, Reach, Rule, Selector};

/// The result of checking a config against a workspace.
///
/// Its [`Display`](fmt::Display) form is the report for people to read: the config's warnings,
/// then a block for each target of each rule, then a count of the violations. A report with no
/// violations shows only its warnings, and one with neither is empty.
///
/// A block holds the violations of a rule with the same target. It shows the shortest of their
/// paths as an example, and lists the ways the target is brought in: each member with its own
/// dependencies on the rule's forbidden paths, where each dependency is the target or a crate
/// outside the workspace. Removing those dependencies fixes every violation in the block, so a
/// member reaching the target only through other members isn't listed.
///
/// ```text
/// error[no-sql]: 5 members depend on sqlx-core
///   e.g. orders-db → db-pool → sqlx-core
///   brought in by:
///   - orders-db via db-pool
///   - orders-domain via db-pool
///   reason: Storage belongs in one crate.
/// ```
///
/// A block with one violation names its source in the header instead. If it also has only one
/// way in, its path already shows that way in, so it's shown without the list, as before blocks
/// were grouped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    violations: Vec<Violation>,
    warnings: Vec<ConfigWarning>,
    /// Crate names that more than one package in the graph has, so the report shows their
    /// versions to tell them apart.
    ambiguous_names: BTreeSet<String>,
}

/// A dependency forbidden by a rule: a source crate depending on a target crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    rule: String,
    reason: String,
    source: String,
    source_version: String,
    target: String,
    target_version: String,
    target_group: Option<String>,
    kind: PathKind,
    path: Vec<Hop>,
    ways_in: Vec<WayIn>,
}

/// A way a [`Violation`]'s target is brought in: an edge on a forbidden path from the source to the
/// target, from a workspace member to the target or to a crate outside the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WayIn {
    member: Hop,
    dependency: Hop,
    /// The most serious kind of the member's edges to the dependency on forbidden paths.
    kind: EdgeKind,
}

/// One step along the path of a [`Violation`]: a dependency of the previous crate, or of the
/// source crate for the first hop, on the crate reached by the hop.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hop {
    name: String,
    version: String,
}

impl Report {
    /// Every violation, ordered by rule (in the order the rules are written), then source crate,
    /// then target crate.
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }
}

impl Violation {
    /// The name of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Why the rule forbids the dependency.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The name of the workspace member that has the forbidden dependency.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The name of the target crate, at the end of the path.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The named group the target is in, if the rule's `to` refers to named groups: the first
    /// of them that the target is in. `None` if the rule names the target's crate directly or by
    /// an inline group.
    pub fn target_group(&self) -> Option<&str> {
        self.target_group.as_deref()
    }

    /// The kind of the path from the source to the target. When the source reaches the target
    /// by forbidden paths of several kinds, this is the most serious: normal, then build, then
    /// dev.
    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// The hops along a shortest path from the source to the target, in order. The first is one
    /// of the source's own dependencies, and the last reaches the target, so a direct
    /// dependency's path is one hop.
    pub fn path(&self) -> &[Hop] {
        &self.path
    }
}

impl Hop {
    /// The name of the crate reached by the hop.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The version of the crate reached by the hop.
    pub fn version(&self) -> &str {
        &self.version
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Blocks are separated by a blank line, with no newline after the last.
        let mut separator = "";
        if !self.warnings.is_empty() {
            for warning in &self.warnings {
                write!(f, "{separator}warning: {warning}")?;
                separator = "\n";
            }
            separator = "\n\n";
        }
        for block in self.blocks() {
            f.write_str(separator)?;
            self.fmt_block(&block, f)?;
            separator = "\n\n";
        }
        if !self.violations.is_empty() {
            let rules: BTreeSet<&str> = self.violations.iter().map(Violation::rule).collect();
            write!(
                f,
                "{separator}{} of {}",
                count(self.violations.len(), "violation"),
                count(rules.len(), "rule"),
            )?;
        }
        Ok(())
    }
}

impl Report {
    /// The violations grouped into blocks, as described on [`Report`]. Blocks are ordered by rule,
    /// then by their first source, then by target, and each block's violations by source.
    fn blocks(&self) -> Vec<Vec<&Violation>> {
        // The violations are ordered by rule, then source, then target, so the blocks are in order
        // of their first violation.
        let mut blocks: Vec<Vec<&Violation>> = Vec::new();
        let mut indexes = BTreeMap::new();
        for violation in &self.violations {
            let key = (
                violation.rule.as_str(),
                violation.target.as_str(),
                violation.target_version.as_str(),
            );
            match indexes.entry(key) {
                Entry::Vacant(entry) => {
                    entry.insert(blocks.len());
                    blocks.push(vec![violation]);
                }
                Entry::Occupied(entry) => blocks[*entry.get()].push(violation),
            }
        }
        blocks
    }

    /// Writes a block of violations, which is never empty.
    fn fmt_block(&self, block: &[&Violation], f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Of equally short paths, the first is from the first source by name.
        let Some(example) = block.iter().min_by_key(|violation| violation.path.len()) else {
            return Ok(());
        };
        let target = self.crate_name(&example.target, &example.target_version);
        write!(f, "error[{}]: ", example.rule)?;
        if let [violation] = block {
            let source = self.crate_name(&violation.source, &violation.source_version);
            write!(f, "{source} depends on {target}")?;
        } else {
            write!(f, "{} depend on {target}", count(block.len(), "member"))?;
        }
        if let Some(group) = &example.target_group {
            write!(f, " ({group})")?;
        }
        let ways_in = ways_in_by_member(block);
        let several_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
        let show_ways = block.len() > 1 || several_ways;
        f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
        f.write_str(&self.crate_name(&example.source, &example.source_version))?;
        for hop in &example.path {
            write!(f, " → {}", self.crate_name(&hop.name, &hop.version))?;
        }
        f.write_str(kind_label(example.kind))?;
        if show_ways {
            f.write_str("\n  brought in by:")?;
            for (member, dependencies) in ways_in {
                self.fmt_ways_in(example, member, &dependencies, f)?;
            }
        }
        write!(f, "\n  reason: {}", example.reason)
    }

    /// Writes one line of a block's ways in: `member`, which depends on each of `dependencies` by
    /// an edge of the given kind. If one of them is the block's target, the line starts with just
    /// the member, as in `- lib, and via codec-compat`.
    fn fmt_ways_in(
        &self,
        example: &Violation,
        member: &Hop,
        dependencies: &BTreeMap<&Hop, EdgeKind>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let is_target =
            |hop: &Hop| hop.name == example.target && hop.version == example.target_version;
        write!(
            f,
            "\n  - {}",
            self.crate_name(&member.name, &member.version)
        )?;
        let mut via = dependencies
            .iter()
            .filter(|(hop, _)| !is_target(hop))
            .peekable();
        if let Some((_, kind)) = dependencies.iter().find(|(hop, _)| is_target(hop)) {
            f.write_str(edge_kind_label(*kind))?;
            if via.peek().is_some() {
                f.write_str(", and")?;
            }
        }
        let mut separator = " via ";
        for (hop, kind) in via {
            write!(
                f,
                "{separator}{}{}",
                self.crate_name(&hop.name, &hop.version),
                edge_kind_label(*kind)
            )?;
            separator = ", ";
        }
        Ok(())
    }

    /// A crate's name, with its version if the graph has more than one version of it.
    fn crate_name(&self, name: &str, version: &str) -> String {
        if self.ambiguous_names.contains(name) {
            format!("{name}@{version}")
        } else {
            name.to_owned()
        }
    }
}

/// The label after a path of `kind`, such as " (dev)". A normal path has none.
fn kind_label(kind: PathKind) -> &'static str {
    match kind {
        PathKind::Normal => "",
        PathKind::Build => " (build)",
        PathKind::Dev => " (dev)",
    }
}

/// The label after a way in by an edge of `kind`, such as " (build)". A normal edge has none.
fn edge_kind_label(kind: EdgeKind) -> &'static str {
    kind_label(path_kind(kind))
}

/// The ways in of a block's violations, by member, then dependency. Where a member has several
/// edges to a dependency, the kind is the most serious of them.
fn ways_in_by_member<'a>(
    block: &[&'a Violation],
) -> BTreeMap<&'a Hop, BTreeMap<&'a Hop, EdgeKind>> {
    let mut by_member: BTreeMap<&Hop, BTreeMap<&Hop, EdgeKind>> = BTreeMap::new();
    for way in block.iter().flat_map(|violation| &violation.ways_in) {
        by_member
            .entry(&way.member)
            .or_default()
            .entry(&way.dependency)
            .and_modify(|kind| *kind = (*kind).min(way.kind))
            .or_insert(way.kind);
    }
    by_member
}

/// `n` of `noun`, such as "1 rule" or "2 rules".
fn count(n: usize, noun: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{plural}")
}

/// A path of dependencies from a source crate to a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Path {
    /// In order from the source crate. Never empty.
    pub(crate) edges: Vec<Edge>,
    /// The kind of the path's least serious edge: any build edge makes it a build path, and a dev
    /// first edge makes it a dev path.
    pub(crate) kind: PathKind,
}

/// A state of the search over a resolution: a node, and the kind of the path to it. The start has
/// no path kind yet.
type State = (Node, Option<PathKind>);

/// A step of the search: from one state, along an edge, to the next.
type Step = (State, Edge, State);

/// Every step of a breadth-first search from the source crate of `resolution`, in the order found.
///
/// The search starts from the source crate on the target platform, and follows its own
/// dependencies for a direct reach, or dependencies through any number of crates for a transitive
/// one.
///
/// - Dev edges are followed only on the first hop.
/// - Each path stops at the first target it reaches, so a target's own dependencies aren't
///   searched.
/// - The source crate is never a target, even if `is_target` says it is.
///
/// It searches (node, path kind) states, so that a node reached by a less serious path is still
/// searched through by a more serious one. Each state is searched once, but every step into it is
/// kept. States are searched in the order they're found, and each node's edges followed in order,
/// so the first step into each state ends the shortest path to it, of the first edges.
fn steps(
    resolution: &Resolution,
    is_target: impl Fn(PackageId) -> bool,
    reach: Reach,
) -> Vec<Step> {
    let mut dependencies: BTreeMap<Node, Vec<Edge>> = BTreeMap::new();
    // The edges are a sorted set, so each node's edges are in order too.
    for edge in &resolution.edges {
        dependencies.entry(edge.from).or_default().push(*edge);
    }
    let start: State = (
        Node {
            package: resolution.source,
            platform: Platform::Target,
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
            // Anything reached through the source again is also reached from the start, by a
            // shorter path of a kind at least as serious.
            if edge.to.package == resolution.source {
                continue;
            }
            let next_kind =
                kind.map_or(path_kind(edge.kind), |kind| kind.max(path_kind(edge.kind)));
            let next = (edge.to, Some(next_kind));
            steps.push((state, *edge, next));
            if !is_target(edge.to.package) && reach == Reach::Transitive && seen.insert(next) {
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

/// The ways in to one target, as described on [`WayIn`]: each (member, dependency) pair, with the
/// most serious kind of the member's edges to the dependency on forbidden paths.
type WaysIn = BTreeMap<(PackageId, PackageId), EdgeKind>;

/// The ways in to each target reached by a forbidden path, as described on [`WayIn`]. `is_member`
/// says whether a package is a workspace member.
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
            // The search never steps on from a target, so a step into another target can't lead
            // to this one.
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

/// Checks every rule, as described on [`crate::Config::check`].
pub(crate) fn check(
    groups: &Groups,
    rules: &[Rule],
    warnings: &[ConfigWarning],
    graph: &Graph,
) -> Report {
    let violations = rules
        .iter()
        .flat_map(|rule| violations(groups, rule, graph))
        .collect();
    Report {
        violations,
        warnings: warnings.to_vec(),
        ambiguous_names: ambiguous_names(graph),
    }
}

/// The violations of a rule, from each of its source members, ordered by source, then target.
fn violations(groups: &Groups, rule: &Rule, graph: &Graph) -> Vec<Violation> {
    let mut resolutions: Vec<_> = graph
        .resolutions()
        .iter()
        // There's a resolution for each workspace member, and only for them, so only members are
        // ever sources.
        .filter(|resolution| selects(groups, &rule.from, graph.package(resolution.source)))
        .collect();
    // Package IDs are ordered by name, then version.
    resolutions.sort_by_key(|resolution| resolution.source);
    let mut violations = Vec::new();
    for resolution in resolutions {
        let source = graph.package(resolution.source);
        let is_target = |package| selects(groups, &rule.to, graph.package(package));
        let steps = steps(resolution, is_target, rule.reach);
        let paths = search(&steps, is_target, &rule.kinds);
        let mut ways_in = ways_in(
            &steps,
            is_target,
            |package| graph.package(package).workspace_member,
            &rule.kinds,
        );
        for (target, path) in paths {
            let target_package = graph.package(target);
            violations.push(Violation {
                rule: rule.name.clone(),
                reason: rule.reason.clone(),
                source: source.name.clone(),
                source_version: source.version.clone(),
                target: target_package.name.clone(),
                target_version: target_package.version.clone(),
                target_group: target_group(groups, &rule.to, target_package).map(str::to_owned),
                kind: path.kind,
                path: path
                    .edges
                    .iter()
                    .map(|edge| hop(graph, edge.to.package))
                    .collect(),
                ways_in: ways_in
                    .remove(&target)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|((member, dependency), kind)| WayIn {
                        member: hop(graph, member),
                        dependency: hop(graph, dependency),
                        kind,
                    })
                    .collect(),
            });
        }
    }
    violations
}

/// The hop to `package`.
fn hop(graph: &Graph, package: PackageId) -> Hop {
    let package = graph.package(package);
    Hop {
        name: package.name.clone(),
        version: package.version.clone(),
    }
}

/// The crate names that more than one package in `graph` has.
fn ambiguous_names(graph: &Graph) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    graph
        .packages()
        .iter()
        .filter(|package| !seen.insert(package.name.as_str()))
        .map(|package| package.name.clone())
        .collect()
}

/// Whether `package` is one of the crates selected by `selector`.
fn selects(groups: &Groups, selector: &Selector, package: &Package) -> bool {
    match selector {
        Selector::Groups(names) => names
            .iter()
            .any(|name| groups.get(name).is_some_and(|group| group.matches(package))),
        Selector::Inline(group) => group.matches(package),
    }
}

/// The first of the named groups in `selector` that `package` is in, if it refers to named
/// groups.
fn target_group<'a>(groups: &Groups, selector: &'a Selector, package: &Package) -> Option<&'a str> {
    match selector {
        Selector::Groups(names) => names
            .iter()
            .find(|name| groups.get(name).is_some_and(|group| group.matches(package)))
            .map(String::as_str),
        Selector::Inline(_) => None,
    }
}

/// The kind of a path made of just one edge of `kind`.
fn path_kind(kind: EdgeKind) -> PathKind {
    match kind {
        EdgeKind::Normal => PathKind::Normal,
        EdgeKind::Build => PathKind::Build,
        EdgeKind::Dev => PathKind::Dev,
    }
}
