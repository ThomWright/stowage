//! The report of checking a config against a workspace, and how it reads.

mod text;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::analysis::{self, Analysis};
use crate::diagnostic::ConfigWarning;
use crate::graph::{EdgeKind, Graph, Package, PackageId, PackageIndex};
use crate::rule::{EntryLocation, PathKind, Rule, Shape};
use text::Styles;

/// The result of checking a config against a workspace.
///
/// Its [`Display`](std::fmt::Display) form is the report for people to read: the config's warnings,
/// then a block for each finding, then a block for each unused entry, then a count of the
/// violations and unused entries. A report with neither shows only its warnings, and one with no
/// warnings either is empty.
///
/// A finding holds the violations of a rule with the same target. It shows one of their paths as an
/// example, the shortest of the kind closest to shipped code, and lists the ways the target is
/// brought in: each workspace member with its own dependencies on the rule's forbidden paths, where
/// each dependency is the target or a package outside the workspace. Removing those dependencies
/// fixes every violation in the finding, so a member reaching the target only through other members
/// isn't listed.
///
/// ```text
/// error[no-sql]: 5 workspace members depend on sqlx-core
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
///   the `allow` entry doesn't match any violation; remove it
///
/// error[no-sql]: unused known violation for orders-domain → sqlx-core
///   the entry in stowage-violations.toml doesn't match any violation; remove it
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    violations: Vec<Violation>,
    unused_entries: Vec<UnusedEntry>,
    warnings: Vec<ConfigWarning>,
    /// Names of packages shown with their versions: those shared by more than one package in the
    /// graph, to tell them apart, and those of packages violating a rule which chooses its packages
    /// by version, to say which is forbidden.
    versioned_names: BTreeSet<String>,
    /// (name, version) pairs shared by more than one package in the graph, so the report shows
    /// their origins too.
    ambiguous_versions: BTreeSet<(String, String)>,
    /// The findings of `violations`, in the order they're shown.
    findings: Vec<Finding>,
}

/// An [`analysis::Finding`] which isn't folded, holding indexes into the report's violations.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Finding {
    /// The dependency violations of a rule with the same target, as described on
    /// [`Analysis::findings`].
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

/// A package forbidden by a rule, in a kind of build the rule checks: a workspace member, which
/// `cargo build` builds, or a package a member depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageViolation {
    rule: String,
    reason: String,
    package: PackageId,
    groups: Vec<String>,
    kind: PathKind,
    /// The path shown for a package reached from workspace members, chosen as a finding's example
    /// is. `None` for a member.
    example: Option<Route>,
    /// The ways in of every workspace member reaching the package.
    ways_in: Vec<WayIn>,
    caused_by: Option<PackageId>,
}

/// A path from a source to a target, as a report shows it.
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
    /// Of the workspace member's edges to the dependency on forbidden paths, the kind closest to
    /// shipped code.
    kind: EdgeKind,
}

/// An entry which doesn't match any of its rule's violations, such as one for a dependency which
/// has been removed. Kept entries must match a violation, so a removed dependency can't come back
/// unnoticed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedEntry {
    rule: String,
    source: String,
    target: String,
    location: EntryLocation,
}

impl Report {
    /// Builds the report of `analysis`, found by analysing `rules` against a workspace, with the
    /// config's `warnings`.
    pub(crate) fn new(
        rules: &[Rule],
        analysis: &Analysis<'_>,
        warnings: Vec<ConfigWarning>,
    ) -> Self {
        let mut violations = Vec::new();
        let mut findings = Vec::new();
        for (index, rule) in rules.iter().enumerate() {
            let findings_of_rule = analysis
                .findings()
                .iter()
                .filter(|finding| finding.rule() == index);
            match &rule.shape {
                Shape::Dependencies { .. } => {
                    // Each of the rule's violations in the analysis, by its index in `violations`.
                    let mut indexes = BTreeMap::new();
                    let of_rule = (analysis.violations().iter().enumerate())
                        .filter(|(_, found)| found.rule == index);
                    for (analysis_index, _) in of_rule {
                        indexes.insert(analysis_index, violations.len());
                        let violation = dependency_violation(analysis, rule, analysis_index);
                        violations.push(Violation::Dependency(violation));
                    }
                    for finding in findings_of_rule.filter(|finding| finding.caused_by().is_none())
                    {
                        let Some(example) = finding.example() else {
                            unreachable!("a dependency rule's finding has violations");
                        };
                        findings.push(Finding::Dependencies {
                            violations: finding.violations().iter().map(|i| indexes[i]).collect(),
                            example: indexes[&example],
                        });
                    }
                }
                Shape::Packages(_) => {
                    let mut findings_of_rule: Vec<&analysis::Finding> = findings_of_rule.collect();
                    findings_of_rule.sort_by_key(|finding| finding.target());
                    for finding in findings_of_rule {
                        if finding.caused_by().is_none() {
                            findings.push(Finding::Package(violations.len()));
                        }
                        let violation = package_violation(analysis, rule, finding);
                        violations.push(Violation::Package(violation));
                    }
                }
            }
        }
        let mut versioned_names = ambiguous(analysis.graph(), |id| id.name.clone());
        versioned_names.extend(
            analysis
                .findings()
                .iter()
                .filter(|finding| rules[finding.rule()].targets().chooses_by_version())
                .map(|finding| analysis.graph().package(finding.target()).name().to_owned()),
        );
        let unused_entries = analysis
            .unused_entries()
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
            versioned_names,
            ambiguous_versions: ambiguous(analysis.graph(), |id| {
                (id.name.clone(), id.version.clone())
            }),
            findings,
        }
    }

    /// Every violation, ordered by rule, in the order the rules are written. A rule's dependency
    /// violations are ordered by source package, then target package, and its package violations
    /// by package.
    pub fn violations(&self) -> &[Violation] {
        &self.violations
    }

    /// Every entry which doesn't match any violation, ordered by rule (in the order the rules are
    /// written), then in the order the entries are written.
    pub fn unused_entries(&self) -> &[UnusedEntry] {
        &self.unused_entries
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Returns the report's [`Display`](std::fmt::Display) form with ANSI colours. The colours only
    /// make it easier to skim: the text is the same.
    ///
    /// They're always included, whether or not the output supports them.
    pub fn coloured(&self) -> impl fmt::Display {
        fmt::from_fn(|f| text::write(self, Styles::COLOURED, f))
    }

    /// Returns the text of the entries in `stowage-violations.toml` for the report's violations: one
    /// for each dependency violation, and one for each workspace member bringing in the package of a
    /// package violation. Each ends with a newline.
    ///
    /// Adding the entries to the config's known violations makes them known. Violations which are
    /// already known aren't in the report, so they aren't repeated. A forbidden workspace member has
    /// no entry, since nothing brings it in.
    pub fn to_known_violations(&self) -> Vec<String> {
        // An entry covers every version and origin of its packages, which are separate violations, or
        // separate ways in.
        let mut seen = BTreeSet::new();
        self.violations
            .iter()
            // Rule and package names can't have characters which need escaping.
            .flat_map(|violation| match violation {
                Violation::Dependency(violation) => vec![format!(
                    "[[violation]]\nrule = \"{}\"\nfrom = \"{}\"\nto = \"{}\"\n",
                    violation.rule,
                    violation.source().name,
                    violation.target.name,
                )],
                Violation::Package(violation) => violation
                    .ways_in
                    .iter()
                    .map(|way| {
                        format!(
                            "[[violation]]\nrule = \"{}\"\npackage = \"{}\"\nbrought-in-by = \"{}\"\n",
                            violation.rule, violation.package.name, way.member.name,
                        )
                    })
                    .collect(),
            })
            .filter(|entry| seen.insert(entry.clone()))
            .collect()
    }

    /// Returns whether the workspace passed the check: no rule is broken, and every entry
    /// matches a violation. Warnings don't fail the check.
    pub fn passed(&self) -> bool {
        self.violations.is_empty() && self.unused_entries.is_empty()
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        text::write(self, Styles::default(), f)
    }
}

/// Returns the ID of the package at `package` in `graph`.
fn id(graph: &Graph, package: PackageIndex) -> PackageId {
    graph.package(package).id.clone()
}

/// Builds the violation of `rule` at `index` in the analysis's violations.
fn dependency_violation(analysis: &Analysis<'_>, rule: &Rule, index: usize) -> DependencyViolation {
    let violation = &analysis.violations()[index];
    let target = analysis.graph().package(violation.target);
    DependencyViolation {
        rule: rule.name.clone(),
        reason: rule.reason.clone(),
        target: target.id.clone(),
        target_groups: groups(rule, target),
        kind: violation.path.kind,
        route: route(analysis, index),
        ways_in: ways_in(analysis, &[index]),
        caused_by: violation.caused_by.map(|cause| id(analysis.graph(), cause)),
    }
}

/// Builds the violation of package rule `rule` by the package of `finding`, one of its findings.
fn package_violation(
    analysis: &Analysis<'_>,
    rule: &Rule,
    finding: &analysis::Finding,
) -> PackageViolation {
    let package = finding.target();
    let example = finding.example();
    PackageViolation {
        rule: rule.name.clone(),
        reason: rule.reason.clone(),
        package: id(analysis.graph(), package),
        groups: groups(rule, analysis.graph().package(package)),
        kind: example.map_or(PathKind::Normal, |index| {
            analysis.violations()[index].path.kind
        }),
        example: example.map(|index| route(analysis, index)),
        ways_in: ways_in(analysis, finding.violations()),
        caused_by: finding.caused_by().map(|cause| id(analysis.graph(), cause)),
    }
}

/// Builds the route of the violation at `index` in the analysis's violations.
fn route(analysis: &Analysis<'_>, index: usize) -> Route {
    let violation = &analysis.violations()[index];
    let path = &violation.path;
    Route {
        source: id(analysis.graph(), violation.source),
        path: path
            .edges
            .iter()
            .map(|edge| id(analysis.graph(), edge.to.package))
            .collect(),
        kind_hop: match path.kind {
            PathKind::Normal => None,
            kind @ (PathKind::Build | PathKind::Dev) => path
                .edges
                .iter()
                .position(|edge| PathKind::of_edge(edge.kind) == kind),
        },
        optional_hops: analysis
            .chains(index)
            .iter()
            .map(|hop| OptionalHop {
                index: hop.index,
                chain: hop
                    .chain
                    .packages
                    .iter()
                    .map(|(package, features)| (id(analysis.graph(), *package), features.clone()))
                    .collect(),
            })
            .collect(),
    }
}

/// Collects the ways in of the violations at `indexes` in the analysis's violations. Where
/// several have the same way in, its kind is the one of them closest to shipped code.
fn ways_in(analysis: &Analysis<'_>, indexes: &[usize]) -> Vec<WayIn> {
    let mut ways_in = analysis::WaysIn::new();
    for &index in indexes {
        for (&way, &kind) in &analysis.violations()[index].ways_in {
            ways_in
                .entry(way)
                .and_modify(|existing| *existing = (*existing).min(kind))
                .or_insert(kind);
        }
    }
    ways_in
        .into_iter()
        .map(|((member, dependency), kind)| WayIn {
            member: id(analysis.graph(), member),
            dependency: id(analysis.graph(), dependency),
            kind,
        })
        .collect()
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

    /// The entry's source package, or the workspace member in its `brought-in-by`, as written.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The entry's target package, or its `package`, as written.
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

    /// The kind of build the package is in that's closest to shipped code: normal for a workspace
    /// member, otherwise the kind of its [`example`](Self::example) path.
    pub fn kind(&self) -> PathKind {
        self.kind
    }

    /// A path to the package from a workspace member, as (member, the packages after it), ending
    /// with the package. It's the shortest path of the kind closest to shipped code, from the first
    /// member by name. `None` if the package is a member, which `cargo build` builds whatever
    /// depends on it.
    pub fn example(&self) -> Option<(&PackageId, &[PackageId])> {
        self.example
            .as_ref()
            .map(|route| (&route.source, route.path.as_slice()))
    }

    /// Another forbidden package of the same rule which causes this one: it's on every forbidden
    /// path to this one, from every workspace member reaching this one, and those members are
    /// exactly the members reaching it. So removing the dependencies on it removes this one too.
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
    /// Only set when that holds for every workspace member with this violation, and those members
    /// are exactly the members with the other violation, so the report can show the two together.
    pub fn caused_by(&self) -> Option<&PackageId> {
        self.caused_by.as_ref()
    }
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
