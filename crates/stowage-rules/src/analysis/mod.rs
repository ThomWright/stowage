//! Analysing a workspace against a config's rules: which dependencies break a rule, and why each
//! target is built.

mod check;
mod explain;
mod findings;
#[cfg(test)]
mod tests;

pub(crate) use check::{EntryIndex, Violation, WaysIn};
pub(crate) use explain::OptionalHop;

use explain::FeatureChains;
pub(crate) use findings::{Finding, example};

use crate::graph::{Graph, PackageIndex};
use crate::rule::Rule;
use crate::workspace::Workspace;

/// The violations of a config's rules in a workspace, grouped into findings, and the entries which
/// don't match any.
#[derive(Debug)]
pub(crate) struct Analysis<'a> {
    graph: &'a Graph,
    violations: Vec<Violation>,
    unused_entries: Vec<EntryIndex>,
    members: Vec<(usize, PackageIndex)>,
    findings: Vec<Finding>,
    chains: FeatureChains,
}

impl<'a> Analysis<'a> {
    /// The workspace's dependency graph, holding the packages indexed by the rest of the analysis.
    pub(crate) fn graph(&self) -> &'a Graph {
        self.graph
    }

    /// Every violation, ordered by rule, in config order, then by source, then by target.
    pub(crate) fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Each entry which doesn't match any violation, in config order, then in the order of each
    /// rule's entries.
    pub(crate) fn unused_entries(&self) -> &[EntryIndex] {
        &self.unused_entries
    }

    /// Each workspace member forbidden by a package rule, as (rule index, member), ordered by rule,
    /// then member. `cargo build` builds every member, so each is a violation whatever depends on
    /// it, and [`violations`](Self::violations) leaves out dependencies on it.
    pub(crate) fn members(&self) -> &[(usize, PackageIndex)] {
        &self.members
    }

    /// The violations grouped into findings, ordered by rule, then by their first source, then by
    /// target. Folded violations are left out: each is shown in the finding of the violation it's
    /// [folded under](Violation::caused_by).
    pub(crate) fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// Returns the chain of features turning on each optional hop of the violation at `example` in
    /// [`violations`](Self::violations), the example of a finding. Empty if it has none.
    pub(crate) fn chains(&self, example: usize) -> &[OptionalHop] {
        self.chains.get(&example).map_or(&[], Vec::as_slice)
    }
}

/// Checks every rule against `workspace`, from each of its source members in turn, then groups the
/// violations into findings and explains why each finding's example is built.
pub(crate) fn analyse<'a>(rules: &[Rule], workspace: &'a Workspace) -> Analysis<'a> {
    let check::Outcome {
        violations,
        unused_entries,
        members,
    } = check::check(rules, workspace.graph());
    let violations = findings::fold(violations);
    let findings = findings::of(&violations);
    let chains = explain::explain(&violations, &findings, workspace.features());
    Analysis {
        graph: workspace.graph(),
        violations,
        unused_entries,
        members,
        findings,
        chains,
    }
}
