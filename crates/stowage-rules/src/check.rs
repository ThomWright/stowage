//! Checking a config's rules against a workspace's dependency graph.

mod search;

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostic::ConfigWarning;
use crate::graph::{Edge, Graph, PackageId};
use crate::report::{Hop, OptionalHop, Report, UnusedException, Violation, WayIn, blocks, example};
use crate::rule::{PathKind, Rule};
use crate::workspace::{FeatureChain, Features, MemberFeatures};
use search::search_rule;

/// Checks every rule, as described on [`crate::Config::check`].
pub(crate) fn check(
    rules: &[Rule],
    warnings: &[ConfigWarning],
    graph: &Graph,
    features: &Features,
) -> Report {
    let mut found = Vec::new();
    let mut unused_exceptions = Vec::new();
    for rule in rules {
        let RuleResult {
            violations: mut rule_found,
            used,
        } = check_rule(rule, graph);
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
                    location: exception.location,
                }),
        );
    }
    let (mut violations, paths): (Vec<Violation>, Vec<(PackageId, Vec<Edge>)>) =
        found.into_iter().unzip();
    fold_only_whole_blocks(&mut violations);
    add_optional_hops(&mut violations, &paths, graph, features);
    Report {
        violations,
        unused_exceptions,
        warnings: warnings.to_vec(),
        ambiguous_names: ambiguous_names(graph),
    }
}

/// Unsets [`Violation::caused_by`] for a block's violations unless they're all caused by the same
/// violation, and its block has exactly the same sources. Otherwise removing that dependency
/// wouldn't remove the block for every member listed in it.
fn fold_only_whole_blocks(violations: &mut [Violation]) {
    type Key<'a> = (&'a str, &'a str, &'a str);
    let mut sources: BTreeMap<Key<'_>, BTreeSet<(&str, &str)>> = BTreeMap::new();
    let mut causes: BTreeMap<Key<'_>, BTreeSet<Option<&Hop>>> = BTreeMap::new();
    for violation in violations.iter() {
        let key = (
            violation.rule.as_str(),
            violation.target.as_str(),
            violation.target_version.as_str(),
        );
        sources
            .entry(key)
            .or_default()
            .insert((&violation.source, &violation.source_version));
        causes
            .entry(key)
            .or_default()
            .insert(violation.caused_by.as_ref());
    }
    let folded: BTreeSet<(String, String, String)> = causes
        .iter()
        .filter(|(key, causes)| {
            let [Some(cause)] = causes.iter().collect::<Vec<_>>()[..] else {
                return false;
            };
            let cause_key = (key.0, cause.name.as_str(), cause.version.as_str());
            sources.get(&cause_key) == sources.get(*key)
        })
        .map(|(key, _)| (key.0.to_owned(), key.1.to_owned(), key.2.to_owned()))
        .collect();
    for violation in violations {
        let key = (
            violation.rule.clone(),
            violation.target.clone(),
            violation.target_version.clone(),
        );
        if !folded.contains(&key) {
            violation.caused_by = None;
        }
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
    features: &Features,
) {
    let mut member_features: BTreeMap<PackageId, Option<MemberFeatures<'_>>> = BTreeMap::new();
    for block in blocks(violations) {
        let Some(index) = example(violations, &block) else {
            continue;
        };
        let (source, edges) = &paths[index];
        if !edges.iter().any(|edge| features.is_optional(*edge)) {
            continue;
        }
        let Some(member_features) = member_features
            .entry(*source)
            .or_insert_with(|| features.member_features(*source))
        else {
            continue;
        };
        violations[index].optional_hops = edges
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                Some(OptionalHop {
                    index,
                    chain: chain_hops(graph, member_features.chain(*edge)?),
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
fn check_rule(rule: &Rule, graph: &Graph) -> RuleResult {
    let mut resolutions: Vec<_> = graph
        .resolutions()
        .iter()
        .filter(|resolution| rule.is_source(graph.package(resolution.source)))
        .collect();
    // Package IDs are ordered by name, then version.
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
        for (package, path) in found.violations {
            let target_package = graph.package(package);
            let violation = Violation {
                rule: rule.name.clone(),
                reason: rule.reason.clone(),
                source: source.name.clone(),
                source_version: source.version.clone(),
                target: target_package.name.clone(),
                target_version: target_package.version.clone(),
                target_groups: rule
                    .to
                    .group_chain(target_package)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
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
                        .position(|edge| PathKind::of_edge(edge.kind) == kind),
                },
                optional_hops: Vec::new(),
                ways_in: found
                    .ways_in
                    .remove(&package)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|((member, dependency), kind)| WayIn {
                        member: hop(graph, member),
                        dependency: hop(graph, dependency),
                        kind,
                    })
                    .collect(),
                caused_by: found.folded.get(&package).map(|&cause| hop(graph, cause)),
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
