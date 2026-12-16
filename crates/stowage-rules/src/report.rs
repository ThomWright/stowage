//! The report of checking a config against a workspace, and how it reads.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::check::{Block, FeatureChains, Outcome};
use crate::diagnostic::ConfigWarning;
use crate::graph::{EdgeKind, Graph, PackageIndex};
use crate::rule::{ExceptionLocation, KNOWN_VIOLATIONS_FILE, PathKind, Rule};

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
    /// The blocks of `violations`, as described on [`Outcome::blocks`].
    blocks: Vec<Block>,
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
    /// features on the chain, as described on [`FeatureChain`](crate::workspace::FeatureChain).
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
    /// Builds the report of `outcome`, found by checking `rules` against `graph`, with the
    /// features in `chains` turning on its examples' optional hops, and the config's `warnings`.
    pub(crate) fn new(
        rules: &[Rule],
        outcome: Outcome,
        chains: &FeatureChains,
        graph: &Graph,
        warnings: Vec<ConfigWarning>,
    ) -> Self {
        let hop = |package: PackageIndex| {
            let package = graph.package(package);
            Hop {
                name: package.name.clone(),
                version: package.version.clone(),
            }
        };
        let violations = outcome
            .violations
            .into_iter()
            .enumerate()
            .map(|(index, violation)| {
                let rule = &rules[violation.rule];
                let source = graph.package(violation.source);
                let target = graph.package(violation.target);
                let path = violation.path;
                Violation {
                    rule: rule.name.clone(),
                    reason: rule.reason.clone(),
                    source: source.name.clone(),
                    source_version: source.version.clone(),
                    target: target.name.clone(),
                    target_version: target.version.clone(),
                    target_groups: rule
                        .to
                        .group_chain(target)
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    kind: path.kind,
                    path: path.edges.iter().map(|edge| hop(edge.to.package)).collect(),
                    kind_hop: match path.kind {
                        PathKind::Normal => None,
                        kind @ (PathKind::Build | PathKind::Dev) => path
                            .edges
                            .iter()
                            .position(|edge| PathKind::of_edge(edge.kind) == kind),
                    },
                    optional_hops: chains
                        .get(&index)
                        .into_iter()
                        .flatten()
                        .map(|(index, chain)| OptionalHop {
                            index: *index,
                            chain: chain
                                .packages
                                .iter()
                                .map(|(package, features)| (hop(*package), features.clone()))
                                .collect(),
                        })
                        .collect(),
                    ways_in: violation
                        .ways_in
                        .into_iter()
                        .map(|((member, dependency), kind)| WayIn {
                            member: hop(member),
                            dependency: hop(dependency),
                            kind,
                        })
                        .collect(),
                    caused_by: violation.caused_by.map(hop),
                }
            })
            .collect();
        let unused_exceptions = outcome
            .unused_exceptions
            .into_iter()
            .map(|(rule, exception)| {
                let rule = &rules[rule];
                let exception = rule.exceptions.get(exception);
                UnusedException {
                    rule: rule.name.clone(),
                    source: exception.from.clone(),
                    target: exception.to.clone(),
                    location: exception.location,
                }
            })
            .collect();
        Self {
            violations,
            unused_exceptions,
            warnings,
            ambiguous_names: ambiguous_names(graph),
            blocks: outcome.blocks,
        }
    }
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

    /// Returns whether the workspace passed the check: no rule is broken, and every exception
    /// matches a violation. Warnings don't fail the check.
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
        let caused = self.caused();
        for block in &self.blocks {
            f.write_str(separator)?;
            self.fmt_block(block, &caused, f)?;
            separator = "\n\n";
        }
        for unused in &self.unused_exceptions {
            let (kind, entry) = match unused.location {
                ExceptionLocation::Allow => ("exception", "the `allow` entry".to_owned()),
                ExceptionLocation::KnownViolations => (
                    "known violation",
                    format!("the entry in {KNOWN_VIOLATIONS_FILE}"),
                ),
            };
            write!(
                f,
                "{separator}error[{}]: unused {kind} for {} → {}\n  \
                 {entry} matches no violation; remove it",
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

/// The targets of the violations caused by each violation, as (name, version, groups), keyed by
/// the rule and the causing violation's target, as (rule, name, version).
type Caused<'a> = BTreeMap<(&'a str, &'a str, &'a str), BTreeSet<(&'a str, &'a str, &'a [String])>>;

/// Writes a target's named groups, outermost first, such as ` (infrastructure › sql)`, or nothing
/// if it's in none.
fn fmt_groups(groups: &[String], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if groups.is_empty() {
        Ok(())
    } else {
        write!(f, " ({})", groups.join(" › "))
    }
}

impl Report {
    /// Writes a block of violations.
    fn fmt_block(
        &self,
        block: &Block,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let example = &self.violations[block.example];
        let block: Vec<&Violation> = block
            .violations
            .iter()
            .map(|&index| &self.violations[index])
            .collect();
        let block = block.as_slice();
        let target = self.crate_name(&example.target, &example.target_version);
        write!(f, "error[{}]: ", example.rule)?;
        if let [violation] = block {
            let source = self.crate_name(&violation.source, &violation.source_version);
            write!(f, "{source} depends on {target}")?;
        } else {
            write!(f, "{} depend on {target}", count(block.len(), "member"))?;
        }
        fmt_groups(&example.target_groups, f)?;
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
        self.fmt_also_brings_in(example, caused, f)?;
        write!(f, "\n  reason: {}", example.reason)
    }

    /// Finds the targets of the violations [caused by](Violation::caused_by) each violation.
    fn caused(&self) -> Caused<'_> {
        let mut caused = Caused::new();
        for violation in &self.violations {
            if let Some(cause) = &violation.caused_by {
                caused
                    .entry((&violation.rule, &cause.name, &cause.version))
                    .or_default()
                    .insert((
                        &violation.target,
                        &violation.target_version,
                        violation.target_groups.as_slice(),
                    ));
            }
        }
        caused
    }

    /// Writes the targets of the violations caused by `example`'s, if there are any, by name.
    fn fmt_also_brings_in(
        &self,
        example: &Violation,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let key = (
            example.rule.as_str(),
            example.target.as_str(),
            example.target_version.as_str(),
        );
        let Some(caused) = caused.get(&key) else {
            return Ok(());
        };
        let mut separator = "\n  also brings in: ";
        for &(name, version, groups) in caused {
            write!(f, "{separator}{}", self.crate_name(name, version))?;
            fmt_groups(groups, f)?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes one line of a block's ways in: `member`, which depends on each of `dependencies` by
    /// an edge of the given kind. If one of them is the block's target, the member is marked as
    /// depending on it directly, as in `- lib (directly), and via codec-compat`.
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
            let kind = match PathKind::of_edge(*kind) {
                PathKind::Normal => "",
                PathKind::Build => ", build",
                PathKind::Dev => ", dev",
            };
            write!(f, " (directly{kind})")?;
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

    /// Returns a crate's name, with its version if the graph has more than one version of it.
    fn crate_name(&self, name: &str, version: &str) -> String {
        if self.ambiguous_names.contains(name) {
            format!("{name}@{version}")
        } else {
            name.to_owned()
        }
    }
}

/// Returns the label of a path of `kind`, such as " (dev)". A normal path has none.
fn kind_label(kind: PathKind) -> &'static str {
    match kind {
        PathKind::Normal => "",
        PathKind::Build => " (build)",
        PathKind::Dev => " (dev)",
    }
}

/// Returns the label after a way in by an edge of `kind`, such as " (build)". A normal edge has
/// none.
fn edge_kind_label(kind: EdgeKind) -> &'static str {
    kind_label(PathKind::of_edge(kind))
}

/// Collects the ways in of a block's violations, by member, then dependency. Where a member has
/// several edges to a dependency, the kind is the most serious of them.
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

/// Formats `n` of `noun`, such as "1 rule" or "2 rules".
fn count(n: usize, noun: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{plural}")
}

/// Finds the crate names shared by more than one package in `graph`.
fn ambiguous_names(graph: &Graph) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    graph
        .packages()
        .iter()
        .filter(|package| !seen.insert(package.name.as_str()))
        .map(|package| package.name.clone())
        .collect()
}
