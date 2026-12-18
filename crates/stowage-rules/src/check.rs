//! Checking a config's rules against a workspace's dependency graph.

mod search;
#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::graph::{Graph, PackageIndex};
use crate::rule::{PathKind, Rule, Shape};
use search::search_rule;
pub(crate) use search::{Path, WaysIn};

/// The violations of a config's rules in a graph, and the entries which match none.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// Ordered by rule, in config order, then by source, then by target.
    pub(crate) violations: Vec<Violation>,
    /// Each entry which matches no violation, in config order, then in the order of each rule's
    /// entries.
    pub(crate) unused_entries: Vec<EntryIndex>,
    /// The violations grouped into findings, ordered by rule, then by their first source, then by
    /// target. A violation [caused by](Violation::caused_by) another is in no finding, since it's
    /// listed in the other's.
    pub(crate) findings: Vec<Finding>,
    /// Each workspace member forbidden by a package rule, as (rule index, member), ordered by rule,
    /// then member. `cargo build` builds every member, so each is a violation whatever depends on
    /// it, and [`violations`](Self::violations) leaves out dependencies on it.
    pub(crate) members: Vec<(usize, PackageIndex)>,
}

/// Where an entry is in a config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntryIndex {
    /// The index of the entry's rule in the config's rules.
    pub(crate) rule: usize,
    /// The index of the entry in its rule's entries.
    pub(crate) entry: usize,
}

/// A dependency forbidden by a rule: a source package depending on a target package.
#[derive(Debug)]
pub(crate) struct Violation {
    /// The index of the violated rule in the config's rules.
    pub(crate) rule: usize,
    pub(crate) source: PackageIndex,
    pub(crate) target: PackageIndex,
    /// The path reported: the shortest of the kind closest to shipped code.
    pub(crate) path: Path,
    /// Each (member, dependency) edge bringing the target in, with its kind closest to shipped
    /// code.
    pub(crate) ways_in: WaysIn,
    /// The target of the violation this one is folded under: removing that one removes this one,
    /// for every source of this one's finding. Only set if every violation of the finding is folded
    /// under the same violation, and the two findings have the same sources.
    pub(crate) caused_by: Option<PackageIndex>,
}

/// The violations of a rule with the same target: one problem for the user to fix, since removing
/// whatever brings the target in fixes them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    /// Indexes into [`Outcome::violations`], ordered by source.
    pub(crate) violations: Vec<usize>,
    /// The index of the violation whose path is shown: the first of those whose path has the kind
    /// closest to shipped code, then is shortest. The first is from the first source by name.
    pub(crate) example: usize,
}

/// Checks every rule against `graph`, from each of its source members in turn.
pub(crate) fn check(rules: &[Rule], graph: &Graph) -> Outcome {
    let mut found = Vec::new();
    let mut unused_entries = Vec::new();
    let mut members = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let rule_members = forbidden_members(rule, graph);
        let (mut rule_found, used) = check_rule(index, rule, graph);
        rule_found.retain(|violation| !rule_members.contains(&violation.target));
        found.append(&mut rule_found);
        members.extend(rule_members.into_iter().map(|member| (index, member)));
        unused_entries.extend(
            (0..rule.entries.iter().count())
                .filter(|entry| !used.contains(entry))
                .map(|entry| EntryIndex { rule: index, entry }),
        );
    }
    let folded = whole_findings_folded(&found);
    let violations: Vec<Violation> = found
        .into_iter()
        .map(|violation| Violation {
            caused_by: violation
                .caused_by
                .filter(|_| folded.contains(&(violation.rule, violation.target))),
            ..violation
        })
        .collect();
    let findings = findings(&violations);
    Outcome {
        violations,
        unused_entries,
        findings,
        members,
    }
}

/// Finds the workspace members forbidden by `rule`, if it's a package rule forbidding normal
/// paths, ordered by index.
fn forbidden_members(rule: &Rule, graph: &Graph) -> Vec<PackageIndex> {
    let Shape::Packages(packages) = &rule.shape else {
        return Vec::new();
    };
    if !rule.kinds.contains(&PathKind::Normal) {
        return Vec::new();
    }
    (0..graph.packages().len())
        .map(PackageIndex::from_index)
        .filter(|&index| {
            let package = graph.package(index);
            package.workspace_member && packages.matches(package)
        })
        .collect()
}

/// Returns the index of the violation shown as the example of `indexes`, some of `violations`
/// ordered by source: the first whose path has the kind closest to shipped code, then is shortest.
pub(crate) fn example(violations: &[Violation], indexes: &[usize]) -> Option<usize> {
    indexes.iter().copied().min_by_key(|&index| {
        let path = &violations[index].path;
        (path.kind, path.edges.len())
    })
}

/// A finding's key: the index of its rule, and its target.
type FindingKey = (usize, PackageIndex);

/// Finds each finding whose violations may stay folded: they're all caused by the same violation,
/// and its finding has exactly the same sources. Otherwise removing that dependency wouldn't remove
/// the finding for every member listed in it.
fn whole_findings_folded(violations: &[Violation]) -> BTreeSet<FindingKey> {
    let mut sources: BTreeMap<FindingKey, BTreeSet<PackageIndex>> = BTreeMap::new();
    let mut causes: BTreeMap<FindingKey, BTreeSet<Option<PackageIndex>>> = BTreeMap::new();
    for violation in violations {
        let key = (violation.rule, violation.target);
        sources.entry(key).or_default().insert(violation.source);
        causes.entry(key).or_default().insert(violation.caused_by);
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

/// Groups `violations` into findings, as described on [`Outcome::findings`].
fn findings(violations: &[Violation]) -> Vec<Finding> {
    // The violations are ordered by rule, then source, then target, so the findings are in order of
    // their first violation.
    let mut findings: Vec<Vec<usize>> = Vec::new();
    let mut indexes = BTreeMap::new();
    for (index, violation) in violations.iter().enumerate() {
        if violation.caused_by.is_some() {
            continue;
        }
        match indexes.entry((violation.rule, violation.target)) {
            Entry::Vacant(entry) => {
                entry.insert(findings.len());
                findings.push(vec![index]);
            }
            Entry::Occupied(entry) => findings[*entry.get()].push(index),
        }
    }
    findings
        .into_iter()
        .filter_map(|finding| {
            let example = example(violations, &finding)?;
            Some(Finding {
                violations: finding,
                example,
            })
        })
        .collect()
}

/// Checks the rule at `index`, `rule`, from each of its source members. Returns its violations,
/// ordered by source, then target, and the indexes of its entries for a dependency which would
/// otherwise be a violation. A violation's `caused_by` is set wherever the search folds it, even
/// if its whole finding doesn't fold.
fn check_rule(index: usize, rule: &Rule, graph: &Graph) -> (Vec<Violation>, BTreeSet<usize>) {
    let mut resolutions: Vec<_> = graph
        .resolutions()
        .iter()
        .filter(|resolution| rule.is_source(graph.package(resolution.source)))
        .collect();
    // Package indexes are ordered by name, version, then origin.
    resolutions.sort_by_key(|resolution| resolution.source);
    let mut violations = Vec::new();
    let mut used = BTreeSet::new();
    for resolution in resolutions {
        let source = graph.package(resolution.source);
        let mut found = search_rule(
            resolution,
            |package| rule.target(source, graph.package(package)),
            |package| graph.package(package).workspace_member,
            rule.reach(),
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
