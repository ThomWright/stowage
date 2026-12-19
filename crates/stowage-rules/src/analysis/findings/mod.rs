//! Grouping violations into findings: the problems for the user to fix.

#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::check::Violation;
use crate::graph::PackageIndex;

/// The violations of a rule with the same target: one problem for the user to fix, since removing
/// whatever brings the target in fixes them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    violations: Vec<usize>,
    example: usize,
}

impl Finding {
    /// Indexes into [`Analysis::violations`](super::Analysis::violations), ordered by source.
    pub(crate) fn violations(&self) -> &[usize] {
        &self.violations
    }

    /// The index of the violation whose path is shown: the first of those whose path has the kind
    /// closest to shipped code, then is shortest. The first is from the first source by name.
    pub(crate) fn example(&self) -> usize {
        self.example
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

/// Groups `violations` into findings, as described on
/// [`Analysis::findings`](super::Analysis::findings).
pub(crate) fn of(violations: &[Violation]) -> Vec<Finding> {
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
