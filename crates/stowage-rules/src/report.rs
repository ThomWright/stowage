//! The report of checking a config against a workspace, and how it reads.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::analysis::check::{self, Outcome};
use crate::analysis::explain::FeatureChains;
use crate::config::KNOWN_VIOLATIONS_FILE;
use crate::diagnostic::ConfigWarning;
use crate::graph::{EdgeKind, Graph, Origin, Package, PackageId, PackageIndex};
use crate::rule::{EntryLocation, PathKind, Rule, Shape};

/// The result of checking a config against a workspace.
///
/// Its [`Display`](std::fmt::Display) form is the report for people to read: the config's warnings,
/// then a block for each finding, then a block for each unused entry, then a count of the
/// violations and unused entries. A report with neither shows only its warnings, and one with no
/// warnings either is empty.
///
/// A finding holds the violations of a rule with the same target. It shows one of their paths as an
/// example, the shortest of the kind closest to shipped code, and lists the ways the target is
/// brought in: each member with its own dependencies on the rule's forbidden paths, where each
/// dependency is the target or a package outside the workspace. Removing those dependencies fixes
/// every violation in the finding, so a member reaching the target only through other members isn't
/// listed.
///
/// ```text
/// error[no-sql]: 5 members depend on sqlx-core
///   e.g. orders-db → db-pool → sqlx-core
///   brought in by:
///   - orders-db via db-pool
///   - orders-domain via db-pool
///   reason: Storage belongs in one package.
/// ```
///
/// Where the example path has a hop to an optional dependency, the finding shows the features
/// turning it on, from the source. Each package on the chain is followed by its features on the
/// chain, in order, and each arrow means "turns on":
///
/// ```text
/// error[no-sql]: orders-domain depends on sqlx-core
///   orders-domain → db-pool → sqlx-core
///   db-pool's optional dependency on sqlx-core is turned on by:
///     orders-domain → db-pool[default → postgres] → sqlx-core
///   reason: Storage belongs in one package.
/// ```
///
/// A chain starting at one of the source's own features ends by saying that the source is checked
/// with all of its features on.
///
/// A finding with one violation names its source in the header instead. If it also has only one
/// way in, its path already shows that way in, so the list is left out.
///
/// A finding whose violations are all [caused by](DependencyViolation::caused_by) the same other
/// violation is folded into that violation's finding, which lists its target instead:
///
/// ```text
/// error[domain-does-no-io]: orders-domain depends on tonic (grpc)
///   orders-domain → tonic
///   also brings in: hyper (http), tokio (async-runtime)
///   reason: The domain does no IO.
/// ```
///
/// A package rule's finding holds one forbidden package. It's shown as a finding of dependency
/// violations is, from every member reaching the package:
///
/// ```text
/// error[no-async-runtime]: tokio is a forbidden package
///   e.g. orders-api → hyper → tokio
///   brought in by:
///   - orders-api via hyper
///   - orders-worker (directly)
///   reason: Checking a dependency graph needs no async runtime.
/// ```
///
/// A forbidden workspace member has no path, since `cargo build` builds it whatever depends on it:
///
/// ```text
/// error[every-member-is-in-a-layer]: ledger is a forbidden package
///   ledger is a workspace member, so `cargo build` builds it
///   reason: The layering rules only check members in a layer.
/// ```
///
/// An unused entry's block says which rule it's in, and where the entry is written:
///
/// ```text
/// error[no-sql]: unused allow entry for orders-domain → sqlx-core
///   the `allow` entry matches no violation; remove it
///
/// error[no-sql]: unused known violation for orders-domain → sqlx-core
///   the entry in stowage-violations.toml matches no violation; remove it
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    violations: Vec<Violation>,
    unused_entries: Vec<UnusedEntry>,
    warnings: Vec<ConfigWarning>,
    /// Names shared by more than one package in the graph, so the report shows their versions to
    /// tell them apart.
    ambiguous_names: BTreeSet<String>,
    /// (name, version) pairs shared by more than one package in the graph, so the report shows
    /// their origins too.
    ambiguous_versions: BTreeSet<(String, String)>,
    /// The findings of `violations`, in the order they're shown.
    findings: Vec<Finding>,
}

/// A [`check::Finding`], or a package violation, holding indexes into the report's violations.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Finding {
    /// The dependency violations of a rule with the same target, as described on
    /// [`Outcome::findings`].
    Dependencies {
        violations: Vec<usize>,
        example: usize,
    },
    /// A package violation.
    Package(usize),
}

/// A violation of a rule: a forbidden dependency, or a forbidden package.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Violation {
    /// A dependency forbidden by a rule with `from` and `to`.
    Dependency(DependencyViolation),
    /// A package forbidden by a rule with `packages`.
    Package(PackageViolation),
}

/// A dependency forbidden by a rule: a source package depending on a target package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyViolation {
    rule: String,
    reason: String,
    target: PackageId,
    target_groups: Vec<String>,
    kind: PathKind,
    route: Route,
    ways_in: Vec<WayIn>,
    /// The violation this one is folded under, as described on [`DependencyViolation::caused_by`].
    caused_by: Option<PackageId>,
}

/// A package forbidden by a rule, which is in the build of the rule's [`kinds`](Self::kind): a
/// workspace member, which `cargo build` builds, or a package reached from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageViolation {
    rule: String,
    reason: String,
    package: PackageId,
    groups: Vec<String>,
    kind: PathKind,
    /// The path shown for a package reached from members, chosen as a finding's example is. `None`
    /// for a member.
    example: Option<Route>,
    /// The ways in of every member reaching the package.
    ways_in: Vec<WayIn>,
    caused_by: Option<PackageId>,
}

/// A path from a source member to a target, as a report shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Route {
    source: PackageId,
    /// The packages after the source, ending with the target.
    path: Vec<PackageId>,
    /// The index in `path` of the first hop by an edge of the path's kind, which is where the path
    /// becomes that kind. `None` for a normal path.
    kind_hop: Option<usize>,
    /// The hops of `path` to optional dependencies, with the features turning each on. Only found
    /// for a finding's example, and empty for the others.
    optional_hops: Vec<OptionalHop>,
}

/// A hop on a [`Route`] to an optional dependency, with the features turning it on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OptionalHop {
    /// The index in the route's `path` of the hop to the optional dependency.
    index: usize,
    /// Each package on the chain of features turning the dependency on, from the source, with its
    /// features on the chain, as described on [`FeatureChain`](crate::workspace::FeatureChain).
    chain: Vec<(PackageId, Vec<String>)>,
}

/// A way a [`DependencyViolation`]'s target is brought in: an edge on a forbidden path from the
/// source to the target, from a workspace member to the target or to a package outside the
/// workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WayIn {
    member: PackageId,
    dependency: PackageId,
    /// Of the member's edges to the dependency on forbidden paths, the kind closest to shipped
    /// code.
    kind: EdgeKind,
}

/// An entry which matches none of its rule's violations, such as one for a dependency which
/// has been removed. Kept entries must match a violation, so a removed dependency can't come
/// back unnoticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedEntry {
    rule: String,
    source: String,
    target: String,
    location: EntryLocation,
}

impl Report {
    /// Builds the report of `outcome`, found by checking `rules` against `graph`, with the
    /// features in `chains` turning on its examples' optional hops, and the config's `warnings`.
    pub(crate) fn new(
        rules: &[Rule],
        outcome: &Outcome,
        chains: &FeatureChains,
        graph: &Graph,
        warnings: Vec<ConfigWarning>,
    ) -> Self {
        let found = Found {
            outcome,
            chains,
            graph,
        };
        let mut violations = Vec::new();
        let mut findings = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let of_rule = || {
                (outcome.violations.iter().enumerate())
                    .filter(move |(_, found)| found.rule == index)
            };
            match &rule.shape {
                Shape::Dependencies { .. } => {
                    // Each of the rule's violations in the outcome, by its index in `violations`.
                    let mut indexes = BTreeMap::new();
                    for (outcome_index, _) in of_rule() {
                        indexes.insert(outcome_index, violations.len());
                        let violation = found.dependency_violation(rule, outcome_index);
                        violations.push(Violation::Dependency(violation));
                    }
                    let findings_of_rule = outcome
                        .findings
                        .iter()
                        .filter(|finding| outcome.violations[finding.example].rule == index);
                    for finding in findings_of_rule {
                        findings.push(Finding::Dependencies {
                            violations: finding.violations.iter().map(|i| indexes[i]).collect(),
                            example: indexes[&finding.example],
                        });
                    }
                }
                Shape::Packages(_) => {
                    // The violations of each forbidden package, by their indexes in the outcome.
                    let mut packages: BTreeMap<PackageIndex, Vec<usize>> = outcome
                        .members
                        .iter()
                        .filter(|(rule, _)| *rule == index)
                        .map(|&(_, member)| (member, Vec::new()))
                        .collect();
                    for (outcome_index, violation) in of_rule() {
                        packages
                            .entry(violation.target)
                            .or_default()
                            .push(outcome_index);
                    }
                    for (package, indexes) in packages {
                        let violation = found.package_violation(rule, package, &indexes);
                        if violation.caused_by.is_none() {
                            findings.push(Finding::Package(violations.len()));
                        }
                        violations.push(Violation::Package(violation));
                    }
                }
            }
        }
        let unused_entries = outcome
            .unused_entries
            .iter()
            .map(|unused| {
                let rule = &rules[unused.rule];
                let entry = rule.entries.get(unused.entry);
                UnusedEntry {
                    rule: rule.name.clone(),
                    source: entry.from.clone(),
                    target: entry.to.clone(),
                    location: entry.location,
                }
            })
            .collect();
        Self {
            violations,
            unused_entries,
            warnings,
            ambiguous_names: ambiguous(graph, |id| id.name.clone()),
            ambiguous_versions: ambiguous(graph, |id| (id.name.clone(), id.version.clone())),
            findings,
        }
    }

    /// Every violation, ordered by rule, in the order the rules are written. A rule's dependency
    /// violations are ordered by source package, then target package, and its package violations
    /// by package.
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Every entry matching no violation, ordered by rule (in the order the rules are
    /// written), then in the order the entries are written.
    pub fn unused_entries(&self) -> &[UnusedEntry] {
        &self.unused_entries
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Returns whether the workspace passed the check: no rule is broken, and every entry
    /// matches a violation. Warnings don't fail the check.
    pub fn passed(&self) -> bool {
        self.violations.is_empty() && self.unused_entries.is_empty()
    }
}

/// What a report is built from: the outcome of a check, with the features turning on its
/// examples' optional hops, and the graph it was checked against.
struct Found<'a> {
    outcome: &'a Outcome,
    chains: &'a FeatureChains,
    graph: &'a Graph,
}

impl Found<'_> {
    fn id(&self, package: PackageIndex) -> PackageId {
        self.graph.package(package).id.clone()
    }

    /// Builds the violation of `rule` at `index` in the outcome's violations.
    fn dependency_violation(&self, rule: &Rule, index: usize) -> DependencyViolation {
        let violation = &self.outcome.violations[index];
        let target = self.graph.package(violation.target);
        DependencyViolation {
            rule: rule.name.clone(),
            reason: rule.reason.clone(),
            target: target.id.clone(),
            target_groups: groups(rule, target),
            kind: violation.path.kind,
            route: self.route(index),
            ways_in: self.ways_in(&[index]),
            caused_by: violation.caused_by.map(|cause| self.id(cause)),
        }
    }

    /// Builds the violation of package rule `rule` by `package`, from the violations at `indexes`
    /// in the outcome's violations, ordered by source. These are empty if `package` is a member.
    fn package_violation(
        &self,
        rule: &Rule,
        package: PackageIndex,
        indexes: &[usize],
    ) -> PackageViolation {
        let example = check::example(&self.outcome.violations, indexes);
        PackageViolation {
            rule: rule.name.clone(),
            reason: rule.reason.clone(),
            package: self.id(package),
            groups: groups(rule, self.graph.package(package)),
            kind: example.map_or(PathKind::Normal, |index| {
                self.outcome.violations[index].path.kind
            }),
            example: example.map(|index| self.route(index)),
            ways_in: self.ways_in(indexes),
            // Either every violation of the package is folded under the same one, or none is.
            caused_by: indexes
                .first()
                .and_then(|&index| self.outcome.violations[index].caused_by)
                .map(|cause| self.id(cause)),
        }
    }

    /// Builds the route of the violation at `index` in the outcome's violations.
    fn route(&self, index: usize) -> Route {
        let violation = &self.outcome.violations[index];
        let path = &violation.path;
        Route {
            source: self.id(violation.source),
            path: path
                .edges
                .iter()
                .map(|edge| self.id(edge.to.package))
                .collect(),
            kind_hop: match path.kind {
                PathKind::Normal => None,
                kind @ (PathKind::Build | PathKind::Dev) => path
                    .edges
                    .iter()
                    .position(|edge| PathKind::of_edge(edge.kind) == kind),
            },
            optional_hops: self
                .chains
                .get(&index)
                .into_iter()
                .flatten()
                .map(|hop| OptionalHop {
                    index: hop.index,
                    chain: hop
                        .chain
                        .packages
                        .iter()
                        .map(|(package, features)| (self.id(*package), features.clone()))
                        .collect(),
                })
                .collect(),
        }
    }

    /// Collects the ways in of the violations at `indexes` in the outcome's violations. Where
    /// several have the same way in, its kind is the one of them closest to shipped code.
    fn ways_in(&self, indexes: &[usize]) -> Vec<WayIn> {
        let mut ways_in = check::WaysIn::new();
        for &index in indexes {
            for (&way, &kind) in &self.outcome.violations[index].ways_in {
                ways_in
                    .entry(way)
                    .and_modify(|existing| *existing = (*existing).min(kind))
                    .or_insert(kind);
            }
        }
        ways_in
            .into_iter()
            .map(|((member, dependency), kind)| WayIn {
                member: self.id(member),
                dependency: self.id(dependency),
                kind,
            })
            .collect()
    }
}

/// Returns the named groups of `rule`'s targets containing `package`, as described on
/// [`DependencyViolation::target_groups`].
fn groups(rule: &Rule, package: &Package) -> Vec<String> {
    rule.targets()
        .group_chain(package)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

impl UnusedEntry {
    /// The name of the rule with the entry.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// The entry's source package, as written.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The entry's target package, as written.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Where the entry is written.
    pub fn location(&self) -> EntryLocation {
        self.location
    }
}

impl Violation {
    /// The name of the rule.
    pub fn rule(&self) -> &str {
        match self {
            Self::Dependency(violation) => violation.rule(),
            Self::Package(violation) => violation.rule(),
        }
    }

    /// Why the rule forbids the dependency or package.
    pub fn reason(&self) -> &str {
        match self {
            Self::Dependency(violation) => violation.reason(),
            Self::Package(violation) => violation.reason(),
        }
    }

    /// The kind of the violation's path, as described on [`DependencyViolation::kind`] and
    /// [`PackageViolation::kind`].
    pub fn kind(&self) -> PathKind {
        match self {
            Self::Dependency(violation) => violation.kind(),
            Self::Package(violation) => violation.kind(),
        }
    }

    /// The target of another violation which causes this one, as described on
    /// [`DependencyViolation::caused_by`] and [`PackageViolation::caused_by`].
    pub fn caused_by(&self) -> Option<&PackageId> {
        match self {
            Self::Dependency(violation) => violation.caused_by(),
            Self::Package(violation) => violation.caused_by(),
        }
    }
}

impl PackageViolation {
    /// The name of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Why the rule forbids the package.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The forbidden package.
    pub fn package(&self) -> &PackageId {
        &self.package
    }

    /// The named groups containing the package, from one referred to by the rule's `packages`
    /// down to the innermost, as described on [`DependencyViolation::target_groups`].
    pub fn groups(&self) -> &[String] {
        &self.groups
    }

    /// The kind of build the package is in, closest to shipped code first: normal for a member,
    /// and otherwise the kind of its [`example`](Self::example) path.
    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// A path to the package from a member, as (member, the packages after it), ending with the
    /// package. It's the shortest path of the kind closest to shipped code, from the first member
    /// by name. `None` if the package is a member, which `cargo build` builds whatever depends
    /// on it.
    pub fn example(&self) -> Option<(&PackageId, &[PackageId])> {
        self.example
            .as_ref()
            .map(|route| (&route.source, route.path.as_slice()))
    }

    /// Another forbidden package of the same rule which causes this one: it's on every forbidden
    /// path to this one, from every member reaching this one, and those members are exactly the
    /// members reaching it. So removing the dependencies on it removes this one too.
    pub fn caused_by(&self) -> Option<&PackageId> {
        self.caused_by.as_ref()
    }
}

impl DependencyViolation {
    /// The name of the rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// Why the rule forbids the dependency.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The workspace member with the forbidden dependency.
    pub fn source(&self) -> &PackageId {
        &self.route.source
    }

    /// The target package, at the end of the path.
    pub fn target(&self) -> &PackageId {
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
    /// by forbidden paths of several kinds, this is the one closest to shipped code: normal,
    /// then build, then dev.
    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// The packages along a shortest path of the violation's [`kind`](Self::kind) from the source
    /// to the target, in order, after the source. The first is one of the source's own
    /// dependencies, and the last is the target, so a direct dependency's path is the target
    /// alone.
    pub fn path(&self) -> &[PackageId] {
        &self.route.path
    }

    /// The target of another violation which causes this one, so removing that dependency removes
    /// this one too. It's another violation of the same rule with the same source, on every
    /// forbidden path to this violation's target, and not caused by another itself.
    ///
    /// Only set when that holds for every member with this violation, and those members are
    /// exactly the members with the other violation, so the report can show the two together.
    pub fn caused_by(&self) -> Option<&PackageId> {
        self.caused_by.as_ref()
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
        for finding in &self.findings {
            f.write_str(separator)?;
            match finding {
                Finding::Dependencies {
                    violations,
                    example,
                } => self.fmt_dependency_finding(violations, *example, &caused, f)?,
                Finding::Package(index) => self.fmt_package_finding(*index, &caused, f)?,
            }
            separator = "\n\n";
        }
        for unused in &self.unused_entries {
            let (kind, entry) = match unused.location {
                EntryLocation::Allow => ("allow entry", "the `allow` entry".to_owned()),
                EntryLocation::KnownViolations => (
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
        for (location, singular, plural) in [
            (
                EntryLocation::Allow,
                "unused allow entry",
                "unused allow entries",
            ),
            (
                EntryLocation::KnownViolations,
                "unused known violation",
                "unused known violations",
            ),
        ] {
            let n = self
                .unused_entries
                .iter()
                .filter(|unused| unused.location == location)
                .count();
            if n > 0 {
                counts.push(count_of(n, singular, plural));
            }
        }
        if !counts.is_empty() {
            write!(f, "{separator}{}", counts.join(", "))?;
        }
        Ok(())
    }
}

/// The targets of the violations caused by each violation, with their groups, keyed by the rule and
/// the causing violation's target.
type Caused<'a> = BTreeMap<(&'a str, &'a PackageId), BTreeSet<(&'a PackageId, &'a [String])>>;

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
    /// Returns the dependency violation at `index` in the report's violations.
    fn dependency(&self, index: usize) -> &DependencyViolation {
        match &self.violations[index] {
            Violation::Dependency(violation) => violation,
            Violation::Package(_) => {
                unreachable!("a finding of dependency violations holds only dependency violations")
            }
        }
    }

    /// Writes a finding of dependency violations: those at `violations` in the report's
    /// violations, with the one at `example` as the example.
    fn fmt_dependency_finding(
        &self,
        violations: &[usize],
        example: usize,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let example = self.dependency(example);
        let finding: Vec<&DependencyViolation> = violations
            .iter()
            .map(|&index| self.dependency(index))
            .collect();
        let finding = finding.as_slice();
        let target = self.package_name(&example.target);
        write!(f, "error[{}]: ", example.rule)?;
        if let [violation] = finding {
            let source = self.package_name(&violation.route.source);
            write!(f, "{source} depends on {target}")?;
        } else {
            write!(f, "{} depend on {target}", count(finding.len(), "member"))?;
        }
        fmt_groups(&example.target_groups, f)?;
        let ways_in = ways_in_by_member(finding.iter().flat_map(|violation| &violation.ways_in));
        let several_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
        let show_ways = finding.len() > 1 || several_ways;
        f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
        self.fmt_route(&example.route, example.kind, f)?;
        if show_ways {
            f.write_str("\n  brought in by:")?;
            for (member, dependencies) in ways_in {
                self.fmt_ways_in(&example.target, member, &dependencies, f)?;
            }
        }
        self.fmt_also_brings_in(&example.rule, &example.target, caused, f)?;
        write!(f, "\n  reason: {}", example.reason)
    }

    /// Writes the finding of the package violation at `index` in the report's violations.
    fn fmt_package_finding(
        &self,
        index: usize,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let Violation::Package(violation) = &self.violations[index] else {
            unreachable!("a package finding holds a package violation");
        };
        let package = self.package_name(&violation.package);
        write!(
            f,
            "error[{}]: {package} is a forbidden package",
            violation.rule
        )?;
        fmt_groups(&violation.groups, f)?;
        match &violation.example {
            None => write!(
                f,
                "\n  {package} is a workspace member, so `cargo build` builds it"
            )?,
            Some(route) => {
                let ways_in = ways_in_by_member(violation.ways_in.iter());
                let show_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
                f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
                self.fmt_route(route, violation.kind, f)?;
                if show_ways {
                    f.write_str("\n  brought in by:")?;
                    for (member, dependencies) in ways_in {
                        self.fmt_ways_in(&violation.package, member, &dependencies, f)?;
                    }
                }
            }
        }
        self.fmt_also_brings_in(&violation.rule, &violation.package, caused, f)?;
        write!(f, "\n  reason: {}", violation.reason)
    }

    /// Finds the targets of the violations [caused by](Violation::caused_by) each violation.
    fn caused(&self) -> Caused<'_> {
        let mut caused = Caused::new();
        for violation in &self.violations {
            let (rule, cause, target, groups) = match violation {
                Violation::Dependency(violation) => (
                    &violation.rule,
                    &violation.caused_by,
                    &violation.target,
                    &violation.target_groups,
                ),
                Violation::Package(violation) => (
                    &violation.rule,
                    &violation.caused_by,
                    &violation.package,
                    &violation.groups,
                ),
            };
            if let Some(cause) = cause {
                caused
                    .entry((rule, cause))
                    .or_default()
                    .insert((target, groups.as_slice()));
            }
        }
        caused
    }

    /// Writes `route`, a path of `kind`, then the features turning on its optional hops.
    fn fmt_route(&self, route: &Route, kind: PathKind, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.package_name(&route.source))?;
        for (index, package) in route.path.iter().enumerate() {
            write!(f, " → {}", self.package_name(package))?;
            if route.kind_hop == Some(index) {
                f.write_str(kind_label(kind))?;
            }
        }
        for optional in &route.optional_hops {
            self.fmt_optional_hop(route, optional, f)?;
        }
        Ok(())
    }

    /// Writes the targets of the violations of `rule` caused by the one to `target`, if there are
    /// any, by name.
    fn fmt_also_brings_in(
        &self,
        rule: &str,
        target: &PackageId,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let Some(caused) = caused.get(&(rule, target)) else {
            return Ok(());
        };
        let mut separator = "\n  also brings in: ";
        for &(target, groups) in caused {
            write!(f, "{separator}{}", self.package_name(target))?;
            fmt_groups(groups, f)?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes one line of a finding's ways in: `member`, which depends on each of `dependencies` by
    /// an edge of the given kind. If one of them is the finding's `target`, the member is marked as
    /// depending on it directly, as in `- lib (directly), and via codec-compat`.
    fn fmt_ways_in(
        &self,
        target: &PackageId,
        member: &PackageId,
        dependencies: &BTreeMap<&PackageId, EdgeKind>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        write!(f, "\n  - {}", self.package_name(member))?;
        let mut via = dependencies
            .iter()
            .filter(|&(&dependency, _)| dependency != target)
            .peekable();
        if let Some(kind) = dependencies.get(target) {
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
        for (dependency, kind) in via {
            write!(
                f,
                "{separator}{}{}",
                self.package_name(dependency),
                edge_kind_label(*kind)
            )?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes the features turning on an optional hop of `route`.
    fn fmt_optional_hop(
        &self,
        route: &Route,
        optional: &OptionalHop,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let from = match optional.index.checked_sub(1) {
            Some(previous) => &route.path[previous],
            None => &route.source,
        };
        let dependency = self.package_name(&route.path[optional.index]);
        write!(
            f,
            "\n  {}'s optional dependency on {dependency} is turned on by:\n    ",
            self.package_name(from)
        )?;
        for (package, features) in &optional.chain {
            f.write_str(&self.package_name(package))?;
            if !features.is_empty() {
                write!(f, "[{}]", features.join(" → "))?;
            }
            f.write_str(" → ")?;
        }
        f.write_str(&dependency)?;
        // The chain starts at the source, so features of its first package are the source's own.
        if let Some((source, features)) = optional.chain.first()
            && !features.is_empty()
        {
            let source = self.package_name(source);
            write!(f, " ({source} is checked with all of its features on)")?;
        }
        Ok(())
    }

    /// Returns a package's name, with its version if the graph has more than one package with
    /// that name. If it has more than one with that name and version too, the origin follows,
    /// unless it's crates.io, as `cargo tree` shows it: `twin@1.0.0 (../external/twin)`.
    fn package_name(&self, id: &PackageId) -> String {
        if !self.ambiguous_names.contains(&id.name) {
            return id.name.clone();
        }
        let name = format!("{}@{}", id.name, id.version);
        if !self
            .ambiguous_versions
            .contains(&(id.name.clone(), id.version.clone()))
        {
            return name;
        }
        match &id.origin {
            Origin::External(source) if source == Origin::CRATES_IO => name,
            Origin::Path(path) if path.is_empty() => format!("{name} (workspace root)"),
            Origin::Path(origin) | Origin::External(origin) => format!("{name} ({origin})"),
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

/// Collects the ways in of a finding's violations, by member, then dependency. Where a member has
/// several edges to a dependency, the kind is the one of them closest to shipped code.
fn ways_in_by_member<'a>(
    ways_in: impl Iterator<Item = &'a WayIn>,
) -> BTreeMap<&'a PackageId, BTreeMap<&'a PackageId, EdgeKind>> {
    let mut by_member: BTreeMap<&PackageId, BTreeMap<&PackageId, EdgeKind>> = BTreeMap::new();
    for way in ways_in {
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
    count_of(n, noun, &format!("{noun}s"))
}

/// Formats `n` of a noun, `singular` or `plural`, such as "1 entry" or "2 entries".
fn count_of(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}

/// Finds the keys shared by more than one package in `graph`, with `key` giving each package's.
fn ambiguous<K: Ord>(graph: &Graph, key: impl Fn(&PackageId) -> K) -> BTreeSet<K> {
    let mut seen = BTreeSet::new();
    graph
        .packages()
        .iter()
        .map(|package| key(&package.id))
        .filter_map(|key| seen.replace(key))
        .collect()
}
