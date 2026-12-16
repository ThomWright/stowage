//! Checking a config's rules against a workspace's dependency graph.

mod report;
mod search;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use crate::diagnostic::ConfigWarning;
use crate::graph::{Edge, EdgeKind, Graph, PackageId};
use crate::rule::{ExceptionLocation, PathKind, Rule};
use crate::workspace::{FeatureChain, Features, MemberFeatures};
use report::{blocks, example};
use search::{path_kind, search_rule};

/// The result of checking a config against a workspace.
///
/// Its [`Display`](std::fmt::Display) form is the report for people to read: the config's warnings,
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
/// A block whose violations are all [caused by](Violation::caused_by) the same other violation is
/// folded into that violation's block, which lists its target instead:
///
/// ```text
/// error[domain-does-no-io]: orders-domain depends on tonic (grpc)
///   orders-domain → tonic
///   also brings in: hyper (http), tokio (async-runtime)
///   reason: The domain does no IO.
/// ```
///
/// An unused exception's block says which rule it's in, and where the exception is written:
///
/// ```text
/// error[no-sql]: unused exception for orders-domain → sqlx-core
///   the `allow` entry matches no violation; remove it
///
/// error[no-sql]: unused known violation for orders-domain → sqlx-core
///   the entry in stowage-violations.toml matches no violation; remove it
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
    target_groups: Vec<String>,
    kind: PathKind,
    path: Vec<Hop>,
    /// The index in `path` of the first hop by an edge of the path's kind, which is where the path
    /// becomes that kind. `None` for a normal path.
    kind_hop: Option<usize>,
    /// The hops of `path` to optional dependencies, with the features turning each on. Only found
    /// for a violation shown as its block's example, and empty for the others.
    optional_hops: Vec<OptionalHop>,
    ways_in: Vec<WayIn>,
    /// The violation this one is folded under, as described on [`Violation::caused_by`].
    caused_by: Option<Hop>,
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
/// has been removed. Kept exceptions must match a violation, so a removed dependency can't come
/// back unnoticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedException {
    rule: String,
    source: String,
    target: String,
    location: ExceptionLocation,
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

    /// Where the exception is written.
    pub fn location(&self) -> ExceptionLocation {
        self.location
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

    /// The named groups containing the target, from one referred to by the rule's `to` down to
    /// the innermost, taking the first in written order at each step: `["infrastructure",
    /// "sql"]` if `to` refers to `infrastructure`, which refers to `sql`. Empty if `to` refers to
    /// no named group containing the target.
    pub fn target_groups(&self) -> &[String] {
        &self.target_groups
    }

    /// The kind of the path from the source to the target. When the source reaches the target
    /// by forbidden paths of several kinds, this is the most serious: normal, then build, then
    /// dev.
    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// The hops along a shortest path of the violation's [`kind`](Self::kind) from the source to
    /// the target, in order. The first is one of the source's own dependencies, and the last
    /// reaches the target, so a direct dependency's path is one hop.
    pub fn path(&self) -> &[Hop] {
        &self.path
    }

    /// The target of another violation which causes this one, so removing that dependency removes
    /// this one too. It's another violation of the same rule with the same source, on every
    /// forbidden path to this violation's target, and not caused by another itself.
    ///
    /// Only set when that holds for every member with this violation, and those members are
    /// exactly the members with the other violation, so the report can show the two together.
    pub fn caused_by(&self) -> Option<&str> {
        self.caused_by.as_ref().map(|hop| hop.name.as_str())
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
                        .position(|edge| path_kind(edge.kind) == kind),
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
