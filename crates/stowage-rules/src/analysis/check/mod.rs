//! Checking a config's rules against a workspace's dependency graph.

pub(super) mod search;

use std::collections::BTreeSet;

use crate::graph::{Graph, PackageIndex};
use crate::rule::{PathKind, Rule, Shape, Target};
use search::search_rule;
pub(crate) use search::{Path, WaysIn};

/// The violations of a config's rules in a graph, and the entries which don't match any.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// Ordered by rule, in config order, then by source, then by target. Each violation's
    /// [`caused_by`](Violation::caused_by) is set wherever the search folds it, even if its whole
    /// finding doesn't fold.
    pub(crate) violations: Vec<Violation>,
    /// Each entry which doesn't match any violation, in config order, then in the order of each
    /// rule's entries.
    pub(crate) unused_entries: Vec<EntryIndex>,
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
    /// for every source of this one's finding. Once [folded](super::findings::fold), it's only set
    /// if every violation of the finding is folded under the same violation, and the two findings
    /// have the same sources.
    pub(crate) caused_by: Option<PackageIndex>,
}

/// Checks every rule against `graph`, from each of its sources in turn.
pub(crate) fn check(rules: &[Rule], graph: &Graph) -> Outcome {
    let mut violations = Vec::new();
    let mut unused_entries = Vec::new();
    let mut members = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        let rule_members = forbidden_members(rule, graph);
        let (mut rule_violations, used) = check_rule(index, rule, &rule_members, graph);
        violations.append(&mut rule_violations);
        members.extend(rule_members.into_iter().map(|member| (index, member)));
        unused_entries.extend(
            (0..rule.entries.iter().count())
                .filter(|entry| !used.contains(entry))
                .map(|entry| EntryIndex { rule: index, entry }),
        );
    }
    Outcome {
        violations,
        unused_entries,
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

/// Checks the rule at `index`, `rule`, from each of its sources. Returns its violations,
/// ordered by source, then target, and the indexes of its entries which match one that would
/// otherwise be reported. A violation's `caused_by` is set wherever the search folds it, even
/// if its whole finding doesn't fold.
///
/// The rule's forbidden members, `members`, ordered by index, aren't targets. `cargo build` builds
/// each of them whatever depends on it, so a dependency on one isn't a violation, and removing it
/// wouldn't remove what's below the member either.
fn check_rule(
    index: usize,
    rule: &Rule,
    members: &[PackageIndex],
    graph: &Graph,
) -> (Vec<Violation>, BTreeSet<usize>) {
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
            |package| {
                let target = rule.target(source, graph.package(package));
                if target == Target::Forbidden && members.binary_search(&package).is_ok() {
                    Target::Unselected
                } else {
                    target
                }
            },
            |package| graph.package(package).workspace_member,
            |member, package| rule.known_way_in(graph.package(member), graph.package(package)),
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
