//! Grouping violations into findings: the problems for the user to fix.

#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::check::Violation;
use crate::graph::PackageIndex;

/// The violations of a rule with the same target, or a workspace member forbidden by a package
/// rule, which has none: one problem for the user to fix, since removing whatever brings the
/// target in fixes every violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    rule: usize,
    target: PackageIndex,
    violations: Vec<usize>,
    example: Option<usize>,
    caused_by: Option<PackageIndex>,
}

impl Finding {
    /// The index of the rule, in config order.
    pub(crate) fn rule(&self) -> usize {
        self.rule
    }

    /// The violations' target, or the forbidden workspace member.
    pub(crate) fn target(&self) -> PackageIndex {
        self.target
    }

    /// Indexes into [`Analysis::violations`](super::Analysis::violations), ordered by source. Empty
    /// for a forbidden workspace member.
    pub(crate) fn violations(&self) -> &[usize] {
        &self.violations
    }

    /// The index of the violation whose path is shown: the first of those whose path has the kind
    /// closest to shipped code, then is shortest. The first is from the first source by name.
    /// `None` for a forbidden workspace member.
    pub(crate) fn example(&self) -> Option<usize> {
        self.example
    }

    /// The target of the finding this one is folded under: the cause of each of its violations,
    /// as described on [`Violation::caused_by`].
    pub(crate) fn caused_by(&self) -> Option<PackageIndex> {
        self.caused_by
    }
}

/// Keeps each of `violations` folded only if its whole finding folds, as described on
/// [`Violation::caused_by`].
pub(crate) fn fold(violations: Vec<Violation>) -> Vec<Violation> {
    let folded = whole_findings_folded(&violations);
    violations
        .into_iter()
        .map(|violation| Violation {
            caused_by: violation
                .caused_by
                .filter(|_| folded.contains(&(violation.rule, violation.target))),
            ..violation
        })
        .collect()
}

/// Returns the index of the violation shown as the example of `indexes`, some of `violations`
/// ordered by source: the first whose path has the kind closest to shipped code, then is shortest.
fn example(violations: &[Violation], indexes: &[usize]) -> Option<usize> {
    indexes.iter().copied().min_by_key(|&index| {
        let path = &violations[index].path;
        (path.kind, path.edges.len())
    })
}

/// A finding's key: the index of its rule, and its target.
type FindingKey = (usize, PackageIndex);

/// Finds each finding whose violations may stay folded: they're all caused by the same violation,
/// and its finding has exactly the same sources. Otherwise removing that dependency wouldn't remove
/// the finding for every workspace member listed in it.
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
            let mut iter = causes.iter();
            let (Some(Some(cause)), None) = (iter.next(), iter.next()) else {
                return false;
            };
            sources.get(&(key.0, *cause)) == sources.get(key)
        })
        .map(|(key, _)| key)
        .collect()
}

/// Groups `violations` and the forbidden `members`, as (rule index, member), into findings, as
/// described on [`Analysis::findings`](super::Analysis::findings).
pub(crate) fn of(violations: &[Violation], members: &[(usize, PackageIndex)]) -> Vec<Finding> {
    // The violations are ordered by rule, then source, then target, so the findings are in order of
    // their first violation.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut indexes = BTreeMap::new();
    for (index, violation) in violations.iter().enumerate() {
        match indexes.entry((violation.rule, violation.target)) {
            Entry::Vacant(entry) => {
                entry.insert(groups.len());
                groups.push(vec![index]);
            }
            Entry::Occupied(entry) => groups[*entry.get()].push(index),
        }
    }
    let mut findings: Vec<Finding> = groups
        .into_iter()
        .map(|indexes| {
            // Every violation of a finding is folded under the same violation, or none is.
            let first = &violations[indexes[0]];
            Finding {
                rule: first.rule,
                target: first.target,
                example: example(violations, &indexes),
                caused_by: first.caused_by,
                violations: indexes,
            }
        })
        .collect();
    findings.extend(members.iter().map(|&(rule, member)| Finding {
        rule,
        target: member,
        violations: Vec::new(),
        example: None,
        caused_by: None,
    }));
    // A stable sort, so each rule's workspace members come after its other findings.
    findings.sort_by_key(|finding| finding.rule);
    findings
}
