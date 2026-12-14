//! Checking a config's rules against a workspace's dependency graph.

mod search;
#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::config::ConfigWarning;
use crate::graph::{Edge, EdgeKind, FeatureChain, Graph, MemberFeatures, PackageId};
use crate::group::Groups;
use crate::rule::{PathKind, Rule, Target};
use search::{path_kind, search, steps, ways_in};

/// The result of checking a config against a workspace.
///
/// Its [`Display`](fmt::Display) form is the report for people to read: the config's warnings,
/// then a block for each target of each rule, then a block for each unused exception, then a
/// count of the violations and unused exceptions. A report with neither shows only its warnings,
/// and one with no warnings either is empty.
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
/// Where the example path has a hop to an optional dependency, the block shows the features turning
/// it on, from the source. Each crate on the chain is followed by its features on the chain, in
/// order, and each arrow means "turns on":
///
/// ```text
/// error[no-sql]: orders-domain depends on sqlx-core
///   orders-domain → db-pool → sqlx-core
///   db-pool's optional dependency on sqlx-core is turned on by:
///     orders-domain → db-pool[default → postgres] → sqlx-core
///   reason: Storage belongs in one crate.
/// ```
///
/// A chain starting at one of the source's own features ends by saying that the source is checked
/// with all of its features on.
///
/// A block with one violation names its source in the header instead. If it also has only one
/// way in, its path already shows that way in, so the list is left out.
///
/// An unused exception's block says which rule it's in:
///
/// ```text
/// error[no-sql]: unused exception for orders-domain → sqlx-core
///   the `allow` entry matches no violation; remove it
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    violations: Vec<Violation>,
    unused_exceptions: Vec<UnusedException>,
    warnings: Vec<ConfigWarning>,
    /// Crate names shared by more than one package in the graph, so the report shows their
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
    /// The index in `path` of the first hop by an edge of the path's kind, which is where the path
    /// becomes that kind. `None` for a normal path.
    kind_hop: Option<usize>,
    /// The hops of `path` to optional dependencies, with the features turning each on. Only found
    /// for a violation shown as its block's example, and empty for the others.
    optional_hops: Vec<OptionalHop>,
    ways_in: Vec<WayIn>,
}

/// A hop on the path of a [`Violation`] to an optional dependency, with the features turning it on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OptionalHop {
    /// The index in the violation's `path` of the hop to the optional dependency.
    index: usize,
    /// Each crate on the chain of features turning the dependency on, from the source, with its
    /// features on the chain, as described on [`FeatureChain`].
    chain: Vec<(Hop, Vec<String>)>,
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

/// An exception which matches none of its rule's violations, such as one for a dependency which
/// has been removed. Kept exceptions must match a violation, so a removed dependency can't come back
/// unnoticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedException {
    rule: String,
    source: String,
    target: String,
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

    /// Every exception matching no violation, ordered by rule (in the order the rules are
    /// written), then in the order the exceptions are written.
    pub fn unused_exceptions(&self) -> &[UnusedException] {
        &self.unused_exceptions
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Whether the workspace passed the check: no rule is broken, and every exception matches a
    /// violation. Warnings don't fail the check.
    pub fn passed(&self) -> bool {
        self.violations.is_empty() && self.unused_exceptions.is_empty()
    }
}

impl UnusedException {
    /// The name of the rule with the exception.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// The exception's source crate, as written.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The exception's target crate, as written.
    pub fn target(&self) -> &str {
        &self.target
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

    /// The named group containing the target, if the rule's `to` refers to named groups: the
    /// first of them containing the target. `None` if the rule names the target's crate directly or by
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

    /// The hops along a shortest path of the violation's [`kind`](Self::kind) from the source to
    /// the target, in order. The first is one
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
        for block in blocks(&self.violations) {
            f.write_str(separator)?;
            self.fmt_block(&block, f)?;
            separator = "\n\n";
        }
        for unused in &self.unused_exceptions {
            write!(
                f,
                "{separator}error[{}]: unused exception for {} → {}\n  \
                 the `allow` entry matches no violation; remove it",
                unused.rule, unused.source, unused.target,
            )?;
            separator = "\n\n";
        }
        let mut counts = Vec::new();
        if !self.violations.is_empty() {
            let rules: BTreeSet<&str> = self.violations.iter().map(Violation::rule).collect();
            counts.push(format!(
                "{} of {}",
                count(self.violations.len(), "violation"),
                count(rules.len(), "rule"),
            ));
        }
        if !self.unused_exceptions.is_empty() {
            counts.push(count(self.unused_exceptions.len(), "unused exception"));
        }
        if !counts.is_empty() {
            write!(f, "{separator}{}", counts.join(", "))?;
        }
        Ok(())
    }
}

/// `violations` grouped into blocks, as described on [`Report`], each a list of indexes into
/// `violations`. Blocks are ordered by rule, then by their first source, then by target, and each
/// block's violations by source.
fn blocks(violations: &[Violation]) -> Vec<Vec<usize>> {
    // The violations are ordered by rule, then source, then target, so the blocks are in order of
    // their first violation.
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    let mut indexes = BTreeMap::new();
    for (index, violation) in violations.iter().enumerate() {
        let key = (
            violation.rule.as_str(),
            violation.target.as_str(),
            violation.target_version.as_str(),
        );
        match indexes.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(blocks.len());
                blocks.push(vec![index]);
            }
            Entry::Occupied(entry) => blocks[*entry.get()].push(index),
        }
    }
    blocks
}

/// The index of the violation whose path is shown as the example of `block`, a block of
/// `violations` as made by [`blocks`]: the first of those with the shortest path, which is from the
/// first source by name. `None` if `block` is empty.
fn example(violations: &[Violation], block: &[usize]) -> Option<usize> {
    block
        .iter()
        .copied()
        .min_by_key(|&index| violations[index].path.len())
}

impl Report {
    /// Writes a block of violations, as made by [`blocks`], which is never empty.
    fn fmt_block(&self, block: &[usize], f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(example) = example(&self.violations, block) else {
            return Ok(());
        };
        let example = &self.violations[example];
        let block: Vec<&Violation> = block.iter().map(|&index| &self.violations[index]).collect();
        let block = block.as_slice();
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
        for (index, hop) in example.path.iter().enumerate() {
            write!(f, " → {}", self.crate_name(&hop.name, &hop.version))?;
            if example.kind_hop == Some(index) {
                f.write_str(kind_label(example.kind))?;
            }
        }
        for optional in &example.optional_hops {
            self.fmt_optional_hop(example, optional, f)?;
        }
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

    /// Writes the features turning on an optional hop of `example`'s path.
    fn fmt_optional_hop(
        &self,
        example: &Violation,
        optional: &OptionalHop,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let (from_name, from_version) = match optional.index.checked_sub(1) {
            Some(previous) => (
                &example.path[previous].name,
                &example.path[previous].version,
            ),
            None => (&example.source, &example.source_version),
        };
        let hop = &example.path[optional.index];
        let dependency = self.crate_name(&hop.name, &hop.version);
        write!(
            f,
            "\n  {}'s optional dependency on {dependency} is turned on by:\n    ",
            self.crate_name(from_name, from_version)
        )?;
        for (crate_, features) in &optional.chain {
            f.write_str(&self.crate_name(&crate_.name, &crate_.version))?;
            if !features.is_empty() {
                write!(f, "[{}]", features.join(" → "))?;
            }
            f.write_str(" → ")?;
        }
        f.write_str(&dependency)?;
        // The chain starts at the source, so features of its first crate are the source's own.
        if let Some((source, features)) = optional.chain.first()
            && !features.is_empty()
        {
            let source = self.crate_name(&source.name, &source.version);
            write!(f, " ({source} is checked with all of its features on)")?;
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

/// The label of a path of `kind`, such as " (dev)". A normal path has none.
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

/// Checks every rule, as described on [`crate::Config::check`].
pub(crate) fn check(
    groups: &Groups,
    rules: &[Rule],
    warnings: &[ConfigWarning],
    graph: &Graph,
) -> Report {
    let mut found = Vec::new();
    let mut unused_exceptions = Vec::new();
    for rule in rules {
        let RuleResult {
            violations: mut rule_found,
            used,
        } = check_rule(groups, rule, graph);
        found.append(&mut rule_found);
        unused_exceptions.extend(
            rule.exceptions
                .iter()
                .enumerate()
                .filter(|(index, _)| !used.contains(index))
                .map(|(_, exception)| UnusedException {
                    rule: rule.name.clone(),
                    source: exception.from.clone(),
                    target: exception.to.clone(),
                }),
        );
    }
    let (mut violations, paths): (Vec<Violation>, Vec<(PackageId, Vec<Edge>)>) =
        found.into_iter().unzip();
    add_optional_hops(&mut violations, &paths, graph);
    Report {
        violations,
        unused_exceptions,
        warnings: warnings.to_vec(),
        ambiguous_names: ambiguous_names(graph),
    }
}

/// Adds the optional hops of each violation shown as a block's example. `paths[i]` is the source
/// package and the edges of the path of `violations[i]`.
///
/// Only examples get them, because finding them means resolving the source's features again,
/// which for every source of a big workspace takes seconds.
fn add_optional_hops(
    violations: &mut [Violation],
    paths: &[(PackageId, Vec<Edge>)],
    graph: &Graph,
) {
    let mut features: BTreeMap<PackageId, Option<MemberFeatures<'_>>> = BTreeMap::new();
    for block in blocks(violations) {
        let Some(index) = example(violations, &block) else {
            continue;
        };
        let (source, edges) = &paths[index];
        if !edges.iter().any(|edge| graph.is_optional(*edge)) {
            continue;
        }
        let Some(features) = features
            .entry(*source)
            .or_insert_with(|| graph.member_features(*source))
        else {
            continue;
        };
        violations[index].optional_hops = edges
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                Some(OptionalHop {
                    index,
                    chain: chain_hops(graph, features.chain(*edge)?),
                })
            })
            .collect();
    }
}

/// The result of checking one rule.
struct RuleResult {
    /// The rule's violations, ordered by source, then target. Each comes with its source package
    /// and the edges of its path.
    violations: Vec<(Violation, (PackageId, Vec<Edge>))>,
    /// The indexes of the rule's exceptions for a dependency which would otherwise be a
    /// violation.
    used: BTreeSet<usize>,
}

/// Checks a rule from each of its source members.
fn check_rule(groups: &Groups, rule: &Rule, graph: &Graph) -> RuleResult {
    let mut resolutions: Vec<_> = graph
        .resolutions()
        .iter()
        .filter(|resolution| rule.is_source(groups, graph.package(resolution.source)))
        .collect();
    // Package IDs are ordered by name, then version.
    resolutions.sort_by_key(|resolution| resolution.source);
    let mut violations = Vec::new();
    let mut used = BTreeSet::new();
    for resolution in resolutions {
        let source = graph.package(resolution.source);
        let target = |package| rule.target(groups, source, graph.package(package));
        // An excepted target isn't a violation, so the search carries on through it.
        let forbidden = |package| target(package) == Target::Forbidden;
        let steps = steps(resolution, forbidden, rule.reach);
        // Excepted targets are reported too, to find the exceptions which are used.
        let paths = search(
            &steps,
            |package| target(package) != Target::Unselected,
            &rule.kinds,
        );
        let mut ways_in = ways_in(
            &steps,
            forbidden,
            |package| graph.package(package).workspace_member,
            &rule.kinds,
        );
        for (package, path) in paths {
            match target(package) {
                Target::Forbidden => {}
                Target::Excepted(index) => {
                    used.insert(index);
                    continue;
                }
                Target::Unselected => unreachable!("only selected targets are reported"),
            }
            let target_package = graph.package(package);
            let violation = Violation {
                rule: rule.name.clone(),
                reason: rule.reason.clone(),
                source: source.name.clone(),
                source_version: source.version.clone(),
                target: target_package.name.clone(),
                target_version: target_package.version.clone(),
                target_group: rule
                    .to
                    .target_group(groups, target_package)
                    .map(str::to_owned),
                kind: path.kind,
                path: path
                    .edges
                    .iter()
                    .map(|edge| hop(graph, edge.to.package))
                    .collect(),
                kind_hop: match path.kind {
                    PathKind::Normal => None,
                    kind @ (PathKind::Build | PathKind::Dev) => path
                        .edges
                        .iter()
                        .position(|edge| path_kind(edge.kind) == kind),
                },
                optional_hops: Vec::new(),
                ways_in: ways_in
                    .remove(&package)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|((member, dependency), kind)| WayIn {
                        member: hop(graph, member),
                        dependency: hop(graph, dependency),
                        kind,
                    })
                    .collect(),
            };
            violations.push((violation, (resolution.source, path.edges)));
        }
    }
    RuleResult { violations, used }
}

/// The hop to `package`.
fn hop(graph: &Graph, package: PackageId) -> Hop {
    let package = graph.package(package);
    Hop {
        name: package.name.clone(),
        version: package.version.clone(),
    }
}

/// The crates and features of `chain`.
fn chain_hops(graph: &Graph, chain: FeatureChain) -> Vec<(Hop, Vec<String>)> {
    chain
        .packages
        .into_iter()
        .map(|(package, features)| (hop(graph, package), features))
        .collect()
}

/// The crate names shared by more than one package in `graph`.
fn ambiguous_names(graph: &Graph) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    graph
        .packages()
        .iter()
        .filter(|package| !seen.insert(package.name.as_str()))
        .map(|package| package.name.clone())
        .collect()
}
