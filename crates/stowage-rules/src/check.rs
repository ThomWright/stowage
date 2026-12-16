//! Checking a config's rules against a workspace's dependency graph.

mod search;
#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{Graph, PackageIndex};
use crate::rule::Rule;
use crate::workspace::{FeatureChain, Features, MemberFeatures};
use search::search_rule;
pub(crate) use search::{Path, WaysIn};

/// The violations of a config's rules in a graph, and the exceptions which match none.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// Ordered by rule, in config order, then by source, then by target.
    pub(crate) violations: Vec<Violation>,
    /// Each exception which matches no violation, as (rule index, exception index), in config
    /// order, then in the order of each rule's exceptions.
    pub(crate) unused_exceptions: Vec<(usize, usize)>,
    /// The blocks of a report: the violations of a rule with the same target crate, as described on
    /// [`crate_key`]. Ordered by rule,
    /// then by their first source, then by target. A violation [caused by](Violation::caused_by)
    /// another is in no block, since it's listed in the other's.
    pub(crate) blocks: Vec<Block>,
}

/// A dependency forbidden by a rule: a source crate depending on a target crate.
#[derive(Debug)]
pub(crate) struct Violation {
    /// The index of the violated rule in the config's rules.
    pub(crate) rule: usize,
    pub(crate) source: PackageIndex,
    pub(crate) target: PackageIndex,
    /// The path reported: the shortest of the most serious kind.
    pub(crate) path: Path,
    /// Each (member, dependency) edge bringing the target in, with its most serious kind.
    pub(crate) ways_in: WaysIn,
    /// The target of the violation this one is folded under: removing that one removes this one,
    /// for every source of this one's block. Only set if every violation of the block is folded
    /// under the same violation, and the two blocks have the same sources.
    pub(crate) caused_by: Option<PackageIndex>,
}

/// The violations of a rule with the same target, shown together in a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    /// Indexes into [`Outcome::violations`], ordered by source.
    pub(crate) violations: Vec<usize>,
    /// The index of the violation whose path is shown: the first of those with the shortest path,
    /// which is from the first source by name.
    pub(crate) example: usize,
}

/// The chain of features turning on each optional hop of a block's example, keyed by the
/// example's index in [`Outcome::violations`], as (index of the hop in the path, chain).
pub(crate) type FeatureChains = BTreeMap<usize, Vec<(usize, FeatureChain)>>;

/// Checks every rule against `graph`, from each of its source members in turn.
pub(crate) fn check(rules: &[Rule], graph: &Graph) -> Outcome {
    let mut found = Vec::new();
    let mut unused_exceptions = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let (mut rule_found, used) = check_rule(index, rule, graph);
        found.append(&mut rule_found);
        unused_exceptions.extend(
            (0..rule.exceptions.iter().count())
                .filter(|exception| !used.contains(exception))
                .map(|exception| (index, exception)),
        );
    }
    let folded = whole_blocks_folded(&found, graph);
    let violations: Vec<Violation> = found
        .into_iter()
        .map(|violation| Violation {
            caused_by: violation
                .caused_by
                .filter(|_| folded.contains(&(violation.rule, crate_key(graph, violation.target)))),
            ..violation
        })
        .collect();
    let blocks = blocks(&violations, graph);
    Outcome {
        violations,
        unused_exceptions,
        blocks,
    }
}

/// A block's key: the index of its rule, and its target's [`crate_key`].
type BlockKey<'g> = (usize, (&'g str, &'g str));

/// Returns the name and version of `package`, which identify a crate in a report. Two packages
/// with the same name and version, such as a workspace member and its published copy, are one
/// crate there.
fn crate_key(graph: &Graph, package: PackageIndex) -> (&str, &str) {
    let package = graph.package(package);
    (package.name(), package.version())
}

/// Finds each block whose violations may stay folded: they're all caused by the same violation,
/// and its block has exactly the same sources. Otherwise removing that dependency wouldn't remove
/// the block for every member listed in it.
fn whole_blocks_folded<'g>(violations: &[Violation], graph: &'g Graph) -> BTreeSet<BlockKey<'g>> {
    let mut sources: BTreeMap<BlockKey<'_>, BTreeSet<PackageIndex>> = BTreeMap::new();
    let mut causes: BTreeMap<BlockKey<'_>, BTreeSet<Option<(&str, &str)>>> = BTreeMap::new();
    for violation in violations {
        let key = (violation.rule, crate_key(graph, violation.target));
        sources.entry(key).or_default().insert(violation.source);
        causes
            .entry(key)
            .or_default()
            .insert(violation.caused_by.map(|cause| crate_key(graph, cause)));
    }
    causes
        .into_iter()
        .filter(|(key, causes)| {
            let [Some(cause)] = causes.iter().collect::<Vec<_>>()[..] else {
                return false;
            };
            sources.get(&(key.0, *cause)) == sources.get(key)
        })
        .map(|(key, _)| key)
        .collect()
}

/// Groups `violations` into blocks, as described on [`Outcome::blocks`].
fn blocks(violations: &[Violation], graph: &Graph) -> Vec<Block> {
    // The violations are ordered by rule, then source, then target, so the blocks are in order of
    // their first violation.
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    let mut indexes = BTreeMap::new();
    for (index, violation) in violations.iter().enumerate() {
        if violation.caused_by.is_some() {
            continue;
        }
        match indexes.entry((violation.rule, crate_key(graph, violation.target))) {
            Entry::Vacant(entry) => {
                entry.insert(blocks.len());
                blocks.push(vec![index]);
            }
            Entry::Occupied(entry) => blocks[*entry.get()].push(index),
        }
    }
    blocks
        .into_iter()
        .filter_map(|block| {
            let example = block
                .iter()
                .copied()
                .min_by_key(|&index| violations[index].path.edges.len())?;
            Some(Block {
                violations: block,
                example,
            })
        })
        .collect()
}

/// Finds the chain of features turning on each optional hop of each block's example.
///
/// Only examples get them, because finding them means resolving the source's features again,
/// which for every source of a big workspace takes seconds.
pub(crate) fn explain(outcome: &Outcome, features: &Features) -> FeatureChains {
    let mut member_features: BTreeMap<PackageIndex, Option<MemberFeatures<'_>>> = BTreeMap::new();
    let mut chains = FeatureChains::new();
    for block in &outcome.blocks {
        let violation = &outcome.violations[block.example];
        let edges = &violation.path.edges;
        if !edges.iter().any(|edge| features.is_optional(*edge)) {
            continue;
        }
        let Some(member_features) = member_features
            .entry(violation.source)
            .or_insert_with(|| features.member_features(violation.source))
        else {
            continue;
        };
        chains.insert(
            block.example,
            edges
                .iter()
                .enumerate()
                .filter_map(|(index, edge)| Some((index, member_features.chain(*edge)?)))
                .collect(),
        );
    }
    chains
}

/// Checks the rule at `index`, `rule`, from each of its source members. Returns its violations,
/// ordered by source, then target, and the indexes of its exceptions for a dependency which would
/// otherwise be a violation. A violation's `caused_by` is set wherever the search folds it, even
/// if its whole block doesn't fold.
fn check_rule(index: usize, rule: &Rule, graph: &Graph) -> (Vec<Violation>, BTreeSet<usize>) {
    let mut resolutions: Vec<_> = graph
        .resolutions()
        .iter()
        .filter(|resolution| rule.is_source(graph.package(resolution.source)))
        .collect();
    // Package indexes are ordered by name, then version.
    resolutions.sort_by_key(|resolution| resolution.source);
    let mut violations = Vec::new();
    let mut used = BTreeSet::new();
    for resolution in resolutions {
        let source = graph.package(resolution.source);
        let mut found = search_rule(
            resolution,
            |package| rule.target(source, graph.package(package)),
            |package| graph.package(package).workspace_member,
            rule.reach,
            &rule.kinds,
        );
        used.append(&mut found.used);
        for (target, path) in found.violations {
            violations.push(Violation {
                rule: index,
                source: resolution.source,
                target,
                path,
                ways_in: found.ways_in.remove(&target).unwrap_or_default(),
                caused_by: found.folded.get(&target).copied(),
            });
        }
    }
    (violations, used)
}
