//! Property tests of analysing random configs against random graphs.
//!
//! The search from one source is tested against a model in
//! `check/search/tests/properties/model.rs`, and which packages a group matches in
//! `group/tests.rs`. These tests trust both, and check what analysing adds to them: choosing each
//! rule's sources and targets, combining what's found from each source, folding only whole
//! findings, and grouping violations into findings. A package rule is tested against the
//! dependency rule it matches but for members.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use proptest::collection::vec;
use proptest::prelude::*;
use proptest::sample::{Index, select, subsequence};

use super::Analysis;
use super::check::search::search_rule;
use super::check::{EntryIndex, Outcome, Path, Violation, WaysIn, check};
use super::explain::FeatureChains;
use super::findings::{self, Finding};
use crate::config::Config;
use crate::graph::{
    Edge, EdgeKind, Graph, Node, Origin, Package, PackageId, PackageIndex, Platform, Resolution,
};
use crate::rule::{PathKind, Rule};

/// The names of generated packages. Few enough that packages often share a name, with different
/// versions or with the same one, like a workspace member and its published copy.
const NAMES: [&str; 4] = ["a", "b", "c", "d"];

const VERSIONS: [&str; 2] = ["1.0.0", "2.0.0"];

/// Where a generated package outside the workspace comes from. Packages with the same name and
/// version can come from different places, like a path package and its crates.io copy.
#[derive(Debug, Clone, Copy)]
enum Place {
    CratesIo,
    Git,
    Path,
}

impl Place {
    /// Returns the origin of the package `name` from this place, or from its own directory if
    /// it's a workspace member.
    fn origin(self, name: &str, workspace_member: bool) -> Origin {
        match self {
            _ if workspace_member => Origin::Path(name.to_owned()),
            Self::CratesIo => Origin::External(Origin::CRATES_IO.to_owned()),
            Self::Git => Origin::External(format!("git+https://example.com/{name}?rev=1#1")),
            Self::Path => Origin::Path(format!("../{name}")),
        }
    }
}

/// The most packages in a generated workspace. Small workspaces still have shared targets,
/// folding and several sources, and failures shrink to something readable.
const MAX_PACKAGES: usize = 6;

/// A generated workspace.
#[derive(Debug, Clone)]
struct WorkspaceSpec {
    /// Each package's (name, version, whether it's a workspace member, whether it has a bin
    /// target, origin), sorted by name, version, then origin. No two share all three.
    packages: Vec<(&'static str, &'static str, bool, bool, Origin)>,
    /// Normal and build dependencies, as (package, dependency, kind). They follow a random order of
    /// the packages, so there are no cycles.
    deps: BTreeSet<(usize, usize, EdgeKind)>,
    /// Dev-dependencies of workspace members, as (member, dependency). They can form a cycle back
    /// to the member, as Cargo allows.
    dev_deps: BTreeSet<(usize, usize)>,
}

impl WorkspaceSpec {
    fn packages(&self) -> Vec<Package> {
        self.packages
            .iter()
            .map(
                |(name, version, workspace_member, has_bin, origin)| Package {
                    id: PackageId {
                        name: (*name).to_owned(),
                        version: (*version).to_owned(),
                        origin: origin.clone(),
                    },
                    workspace_member: *workspace_member,
                    has_bin: *has_bin,
                },
            )
            .collect()
    }

    /// Returns the names of the workspace members, which are all different.
    fn member_names(&self) -> Vec<&'static str> {
        self.packages
            .iter()
            .filter(|package| package.2)
            .map(|package| package.0)
            .collect()
    }

    /// Builds what Cargo builds for `member`: its dev-dependencies, then every dependency reached
    /// through normal and build dependencies. A build dependency, and everything after it, is
    /// built for the host.
    fn resolution(&self, member: usize) -> Resolution {
        let node = |index, platform| Node {
            package: PackageIndex::from_index(index),
            platform,
        };
        let source = node(member, Platform::Target);
        let mut edges: BTreeSet<Edge> = self
            .dev_deps
            .iter()
            .filter(|&&(from, _)| from == member)
            .map(|&(_, to)| Edge {
                from: source,
                to: node(to, Platform::Target),
                kind: EdgeKind::Dev,
            })
            .collect();
        let mut reached = BTreeSet::from([source]);
        let mut todo: Vec<Node> = edges.iter().map(|edge| edge.to).collect();
        todo.push(source);
        while let Some(from) = todo.pop() {
            for &(package, dependency, kind) in &self.deps {
                if package != from.package.index() {
                    continue;
                }
                let platform = match kind {
                    EdgeKind::Build => Platform::Host,
                    EdgeKind::Normal | EdgeKind::Dev => from.platform,
                };
                let to = node(dependency, platform);
                edges.insert(Edge { from, to, kind });
                if reached.insert(to) {
                    todo.push(to);
                }
            }
        }
        Resolution {
            source: source.package,
            platform: Platform::Target,
            features: BTreeMap::new(),
            edges,
        }
    }

    /// Builds the graph, with the resolutions in reverse order, since a graph's resolutions
    /// needn't be ordered.
    fn graph(&self) -> Graph {
        let resolutions = (0..self.packages.len())
            .rev()
            .filter(|&index| self.packages[index].2)
            .map(|index| self.resolution(index))
            .collect();
        Graph::new(self.packages(), resolutions)
    }
}

/// A generated config. Its named groups are `core`, some workspace members, and `others`, any of
/// the names.
#[derive(Debug, Clone)]
struct ConfigSpec {
    core: Vec<&'static str>,
    others: Vec<&'static str>,
    rules: Vec<RuleSpec>,
}

#[derive(Debug, Clone)]
struct RuleSpec {
    /// The TOML of `from`.
    from: String,
    /// The TOML of `to`'s conditions, other than `except`.
    to: String,
    /// The name of the package left out of `to`, if any.
    except: Option<&'static str>,
    reach: &'static str,
    kinds: Vec<&'static str>,
    /// Picks of the `allow` entries' sources and targets, among the rule's.
    picks: Vec<(Index, Index)>,
    /// The `allow` entries, as (source, target), each a package name. Worked out from `picks` once
    /// the rule's sources and targets are known.
    allow: Vec<(&'static str, &'static str)>,
}

/// A change to a config, to compare checking it with checking the original.
#[derive(Debug, Clone, Copy, Default)]
struct Change {
    /// Leaves out this `allow` entry, as (rule index, entry index).
    without_allow: Option<(usize, usize)>,
    /// Leaves out the `except` of the rule at this index.
    without_except: Option<usize>,
}

impl ConfigSpec {
    fn toml(&self, change: Change) -> String {
        let list = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
            format!("[{}]", names.join(", "))
        };
        let mut toml = format!(
            "[groups]\ncore = {{ name = {} }}\nothers = {{ name = {} }}\n",
            list(&self.core),
            list(&self.others),
        );
        for (index, rule) in self.rules.iter().enumerate() {
            let to = match rule.except {
                Some(except) if change.without_except != Some(index) => {
                    format!("{{ {}, except = {except:?} }}", rule.to)
                }
                _ => format!("{{ {} }}", rule.to),
            };
            let allow: Vec<String> = rule
                .allow
                .iter()
                .enumerate()
                .filter(|&(entry, _)| change.without_allow != Some((index, entry)))
                .map(|(_, (from, to))| {
                    format!("{{ from = {from:?}, to = {to:?}, reason = \"r\" }}")
                })
                .collect();
            write!(
                toml,
                "\n[[forbid]]\nname = \"r{index}\"\nfrom = {}\nto = {to}\nreach = {:?}\n\
                 kinds = {}\nreason = \"r\"\nallow = [{}]\n",
                rule.from,
                rule.reach,
                list(&rule.kinds),
                allow.join(", "),
            )
            .expect("writing to a string succeeds");
        }
        toml
    }
}

impl ConfigSpec {
    /// Returns a config with only the rule at `index`, written with its `to` and `kinds`: as a
    /// package rule forbidding `to`, or as a transitive dependency rule from every member to `to`.
    fn package_rule_toml(&self, index: usize, as_package_rule: bool) -> String {
        let rule = &self.rules[index];
        let list = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
            format!("[{}]", names.join(", "))
        };
        let to = match rule.except {
            Some(except) => format!("{{ {}, except = {except:?} }}", rule.to),
            None => format!("{{ {} }}", rule.to),
        };
        let selection = if as_package_rule {
            format!("packages = {to}")
        } else {
            format!("from = {{ workspace = true }}\nto = {to}\nreach = \"transitive\"")
        };
        format!(
            "[groups]\ncore = {{ name = {} }}\nothers = {{ name = {} }}\n\n\
             [[forbid]]\nname = \"r\"\n{selection}\nkinds = {}\nreason = \"r\"\n",
            list(&self.core),
            list(&self.others),
            list(&rule.kinds),
        )
    }
}

/// A workspace and a valid config for it.
#[derive(Debug, Clone)]
struct Case {
    workspace: WorkspaceSpec,
    config: ConfigSpec,
}

impl Case {
    /// Parses the config with `change` made to it.
    fn config(&self, change: Change) -> Config {
        self.parse(&self.config.toml(change))
    }

    /// Parses `toml`, a config generated for the workspace.
    fn parse(&self, toml: &str) -> Config {
        match Config::parse_for(toml, &self.workspace.packages()) {
            Ok(config) => config,
            Err(errors) => panic!("generated config is invalid:\n{toml}\n{errors}"),
        }
    }
}

/// Generates workspaces: up to [`MAX_PACKAGES`] packages, at least one of them a workspace
/// member, with any dependencies Cargo allows between them.
fn workspaces() -> impl Strategy<Value = WorkspaceSpec> {
    vec(
        (
            select(NAMES.to_vec()),
            select(VERSIONS.to_vec()),
            any::<bool>(),
            any::<bool>(),
            select(vec![Place::CratesIo, Place::Git, Place::Path]),
        ),
        2..=MAX_PACKAGES,
    )
    .prop_map(|mut packages| {
        packages.sort_unstable_by_key(|&(name, version, ..)| (name, version));
        // Cargo allows only one workspace member with each name.
        let mut members = BTreeSet::new();
        for package in &mut packages {
            if package.2 && !members.insert(package.0) {
                package.2 = false;
            }
        }
        if members.is_empty() {
            packages[0].2 = true;
        }
        let mut packages: Vec<_> = packages
            .into_iter()
            .map(|(name, version, member, bin, place)| {
                (name, version, member, bin, place.origin(name, member))
            })
            .collect();
        // Cargo identifies a package by its name, version and origin, so no two share all three.
        packages.sort_by(|a, b| (a.0, a.1, &a.4).cmp(&(b.0, b.1, &b.4)));
        packages.dedup_by(|a, b| (a.0, a.1, &a.4) == (b.0, b.1, &b.4));
        packages
    })
    .prop_flat_map(|packages| {
        let len = packages.len();
        (
            Just(packages),
            Just((0..len).collect::<Vec<_>>()).prop_shuffle(),
            vec(
                (
                    0..len,
                    0..len,
                    select(vec![EdgeKind::Normal, EdgeKind::Build]),
                ),
                len..=len * 4,
            ),
            vec((0..len, 0..len), 0..=len),
        )
    })
    .prop_map(|(packages, rank, deps, dev_deps)| WorkspaceSpec {
        deps: deps
            .into_iter()
            .filter(|&(from, to, _)| rank[from] < rank[to])
            .collect(),
        dev_deps: dev_deps
            .into_iter()
            .filter(|&(from, to)| packages[from].2 && from != to)
            .collect(),
        packages,
    })
}

/// Generates up to 3 rules, whose sources are among `members`.
fn configs(members: Vec<&'static str>) -> impl Strategy<Value = ConfigSpec> {
    let len = members.len();
    let names = |names: Vec<&str>| {
        let names: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
        format!("[{}]", names.join(", "))
    };
    let from = prop_oneof![
        subsequence(members.clone(), 1..=len)
            .prop_map(move |picked| format!("{{ name = {} }}", names(picked))),
        Just("{ workspace = true }".to_owned()),
        Just("{ group = \"core\" }".to_owned()),
        select(members.clone())
            .prop_map(|member| format!("{{ workspace = true, except = {member:?} }}")),
    ];
    let to = prop_oneof![
        subsequence(NAMES.to_vec(), 1..=NAMES.len())
            .prop_map(move |picked| format!("name = {}", names(picked))),
        Just("workspace = false".to_owned()),
        Just("workspace = true".to_owned()),
        Just("bin = true".to_owned()),
        Just("group = \"others\"".to_owned()),
    ];
    let rule = (
        from,
        to,
        proptest::option::of(select(NAMES.to_vec())),
        select(vec!["direct", "transitive"]),
        subsequence(vec!["normal", "build", "dev"], 1..=3),
        vec(any::<(Index, Index)>(), 0..=2),
    )
        .prop_map(|(from, to, except, reach, kinds, picks)| RuleSpec {
            from,
            to,
            except,
            reach,
            kinds,
            picks,
            allow: Vec::new(),
        });
    (
        subsequence(members, 1..=len),
        subsequence(NAMES.to_vec(), 1..=NAMES.len()),
        vec(rule, 1..=3),
    )
        .prop_map(|(core, others, rules)| ConfigSpec {
            core,
            others,
            rules,
        })
}

/// Generates workspaces with a valid config. Each `allow` entry names one of its rule's sources
/// and one of its targets.
fn cases() -> impl Strategy<Value = Case> {
    workspaces()
        .prop_flat_map(|workspace| {
            let members = workspace.member_names();
            (Just(workspace), configs(members))
        })
        .prop_filter_map("the config is invalid", |(workspace, mut config)| {
            let packages = workspace.packages();
            let parsed = Config::parse_for(&config.toml(Change::default()), &packages).ok()?;
            for (spec, rule) in config.rules.iter_mut().zip(parsed.rules()) {
                let names = |selected: &dyn Fn(&Package) -> bool| -> Vec<&'static str> {
                    let names: BTreeSet<_> = (0..packages.len())
                        .filter(|&index| selected(&packages[index]))
                        .map(|index| workspace.packages[index].0)
                        .collect();
                    names.into_iter().collect()
                };
                let sources = names(&|package| rule.is_source(package));
                let targets = names(&|package| rule.targets().matches(package));
                if targets.is_empty() {
                    continue;
                }
                let allow: BTreeSet<_> = spec
                    .picks
                    .iter()
                    .map(|(source, target)| (*source.get(&sources), *target.get(&targets)))
                    .collect();
                spec.allow = allow.into_iter().collect();
            }
            Some(Case { workspace, config })
        })
}

/// A violation, with every field compared.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    rule: usize,
    source: PackageIndex,
    target: PackageIndex,
    path: Path,
    ways_in: WaysIn,
    caused_by: Option<PackageIndex>,
}

impl From<&Violation> for Found {
    fn from(violation: &Violation) -> Self {
        Found {
            rule: violation.rule,
            source: violation.source,
            target: violation.target,
            path: violation.path.clone(),
            ways_in: violation.ways_in.clone(),
            caused_by: violation.caused_by,
        }
    }
}

/// What an analysis finds, with every field compared: of an [`Analysis`], or as expected by the
/// definitions on [`Analysis`] and [`Violation`].
#[derive(Debug, PartialEq)]
struct ComparableAnalysis {
    violations: Vec<Found>,
    unused_entries: Vec<EntryIndex>,
    findings: Vec<Finding>,
}

impl From<&Analysis<'_>> for ComparableAnalysis {
    fn from(analysis: &Analysis<'_>) -> Self {
        ComparableAnalysis {
            violations: analysis.violations.iter().map(Found::from).collect(),
            unused_entries: analysis.unused_entries.clone(),
            findings: analysis.findings.clone(),
        }
    }
}

/// Analyses `graph` as [`analyse`](super::analyse) does, but finds no feature chains, since those
/// need a workspace loaded by Cargo.
fn analyse_graph<'a>(rules: &[Rule], graph: &'a Graph) -> Analysis<'a> {
    let Outcome {
        violations,
        unused_entries,
        members,
    } = check(rules, graph);
    let violations = findings::fold(violations);
    let findings = findings::of(&violations);
    Analysis {
        graph,
        violations,
        unused_entries,
        members,
        findings,
        chains: FeatureChains::new(),
    }
}

/// Works out what analysing `rules` against `graph` should find. Trusts [`search_rule`] for what's
/// found from one source, and [`Rule`] for which packages it selects.
fn expected(rules: &[Rule], graph: &Graph) -> ComparableAnalysis {
    // Every violation of each rule from each of its sources, and each entry used by any.
    let mut found = Vec::new();
    let mut unused_entries = Vec::new();
    let mut members: Vec<&Resolution> = graph.resolutions().iter().collect();
    members.sort_by_key(|resolution| resolution.source);
    for (index, rule) in rules.iter().enumerate() {
        let mut used = BTreeSet::new();
        for resolution in &members {
            let source = graph.package(resolution.source);
            if !rule.is_source(source) {
                continue;
            }
            let search = search_rule(
                resolution,
                |package| rule.target(source, graph.package(package)),
                |package| graph.package(package).workspace_member,
                rule.reach(),
                &rule.kinds,
            );
            used.extend(search.used);
            for (target, path) in search.violations {
                found.push(Found {
                    rule: index,
                    source: resolution.source,
                    target,
                    path,
                    ways_in: search.ways_in.get(&target).cloned().unwrap_or_default(),
                    caused_by: search.folded.get(&target).copied(),
                });
            }
        }
        let count = rule.entries.iter().count();
        unused_entries.extend(
            (0..count)
                .filter(|entry| !used.contains(entry))
                .map(|entry| EntryIndex { rule: index, entry }),
        );
    }

    // A violation stays folded only if every violation of its finding is folded under the same
    // package, and that package's finding has the same sources.
    let finding_of = |rule: usize, target: PackageIndex| {
        found
            .iter()
            .filter(move |other| other.rule == rule && other.target == target)
    };
    let sources_of = |rule, target| -> BTreeSet<PackageIndex> {
        finding_of(rule, target).map(|other| other.source).collect()
    };
    let caused_by: Vec<Option<PackageIndex>> = found
        .iter()
        .map(|violation| {
            violation.caused_by.filter(|&cause| {
                finding_of(violation.rule, violation.target)
                    .all(|other| other.caused_by == Some(cause))
                    && sources_of(violation.rule, violation.target)
                        == sources_of(violation.rule, cause)
            })
        })
        .collect();
    for (violation, caused_by) in found.iter_mut().zip(caused_by) {
        violation.caused_by = caused_by;
    }

    // The violations not folded, grouped by rule and target package.
    let mut findings: Vec<Vec<usize>> = Vec::new();
    for (index, violation) in found.iter().enumerate() {
        if violation.caused_by.is_some() {
            continue;
        }
        let key = (violation.rule, violation.target);
        match findings
            .iter_mut()
            .find(|finding| (found[finding[0]].rule, found[finding[0]].target) == key)
        {
            Some(finding) => finding.push(index),
            None => findings.push(vec![index]),
        }
    }
    findings.sort_by_key(|finding| {
        let first = &found[finding[0]];
        (first.rule, first.source, first.target)
    });
    let findings = findings
        .into_iter()
        .map(|finding| Finding {
            example: *finding
                .iter()
                .min_by_key(|&&index| (found[index].path.kind, found[index].path.edges.len()))
                .expect("a finding has a violation"),
            violations: finding,
        })
        .collect();

    ComparableAnalysis {
        violations: found,
        unused_entries,
        findings,
    }
}

/// Returns each violation's (rule, source, target).
fn pairs(analysis: &Analysis<'_>) -> BTreeSet<(usize, PackageIndex, PackageIndex)> {
    analysis
        .violations
        .iter()
        .map(|violation| (violation.rule, violation.source, violation.target))
        .collect()
}

proptest! {
    // Many cases, since most rules in a small random workspace find no violation, and few fold.
    #![proptest_config(ProptestConfig::with_cases(1024))]

    /// An analysis finds what [`expected`] does: every field of every violation, in order, the
    /// unused entries, and the findings.
    #[test]
    fn an_analysis_finds_what_is_expected(case in cases()) {
        let config = case.config(Change::default());
        let graph = case.workspace.graph();
        let analysis = analyse_graph(config.rules(), &graph);
        prop_assert_eq!(ComparableAnalysis::from(&analysis), expected(config.rules(), &graph));
    }

    /// Checking several rules finds what checking each rule on its own does.
    #[test]
    fn each_rule_is_checked_on_its_own(case in cases()) {
        let config = case.config(Change::default());
        let graph = case.workspace.graph();
        let all = ComparableAnalysis::from(&analyse_graph(config.rules(), &graph));
        let mut offset = 0;
        for (index, rule) in config.rules().iter().enumerate() {
            let alone = analyse_graph(std::slice::from_ref(rule), &graph);
            let alone = ComparableAnalysis::from(&alone);
            let violations: Vec<&Found> =
                all.violations.iter().filter(|found| found.rule == index).collect();
            prop_assert_eq!(violations.len(), alone.violations.len());
            for (found, alone) in violations.iter().zip(&alone.violations) {
                prop_assert_eq!(&Found { rule: 0, ..(*found).clone() }, alone);
            }
            let unused: Vec<EntryIndex> = all
                .unused_entries
                .iter()
                .filter(|unused| unused.rule == index)
                .map(|unused| EntryIndex { rule: 0, ..*unused })
                .collect();
            prop_assert_eq!(unused, alone.unused_entries);
            let findings: Vec<Finding> = all
                .findings
                .iter()
                .filter(|finding| all.violations[finding.example].rule == index)
                .map(|finding| Finding {
                    violations: finding.violations.iter().map(|index| index - offset).collect(),
                    example: finding.example - offset,
                })
                .collect();
            prop_assert_eq!(findings, alone.findings);
            offset += violations.len();
        }
    }

    /// An entry is unused exactly if leaving it out of the config adds no violation. Since an
    /// entry covers its source and target through any path, from any source, leaving out a
    /// used one adds at least one.
    #[test]
    fn an_entry_is_unused_exactly_if_leaving_it_out_adds_no_violation(case in cases()) {
        let graph = case.workspace.graph();
        let config = case.config(Change::default());
        let analysis = analyse_graph(config.rules(), &graph);
        for (rule, spec) in case.config.rules.iter().enumerate() {
            for entry in 0..spec.allow.len() {
                let without = case.config(Change {
                    without_allow: Some((rule, entry)),
                    ..Change::default()
                });
                let more = pairs(&analyse_graph(without.rules(), &graph));
                let unused = analysis.unused_entries.contains(&EntryIndex { rule, entry });
                prop_assert!(pairs(&analysis).is_subset(&more));
                prop_assert_eq!(more == pairs(&analysis), unused, "allow entry {} of rule {}", entry, rule);
            }
        }
    }

    /// Leaving a package out of a rule's `to` removes the violations of that package, and no
    /// others.
    #[test]
    fn except_removes_only_violations_of_its_package(case in cases()) {
        let graph = case.workspace.graph();
        let config = case.config(Change::default());
        let analysis = analyse_graph(config.rules(), &graph);
        for (rule, spec) in case.config.rules.iter().enumerate() {
            let Some(except) = spec.except else { continue };
            let without = case.config(Change {
                without_except: Some(rule),
                ..Change::default()
            });
            let expected: BTreeSet<_> = pairs(&analyse_graph(without.rules(), &graph))
                .into_iter()
                .filter(|&(other, _, target)| {
                    other != rule || graph.package(target).name() != except
                })
                .collect();
            prop_assert_eq!(pairs(&analysis), expected);
        }
    }

    /// A package rule finds what a transitive dependency rule from every member to the same
    /// packages does, but for the members it forbids. `cargo build` builds every member, so a
    /// package rule forbidding normal paths forbids each member it matches, whatever depends on
    /// it. Dependencies on those members aren't violations of their own, and nothing is folded
    /// under them.
    #[test]
    fn a_package_rule_finds_what_a_rule_from_every_member_does_but_for_members(case in cases()) {
        let graph = case.workspace.graph();
        for index in 0..case.config.rules.len() {
            let packages = case.parse(&case.config.package_rule_toml(index, true));
            let dependencies = case.parse(&case.config.package_rule_toml(index, false));
            let [rule] = packages.rules() else { unreachable!("the config has one rule") };
            let members: Vec<PackageIndex> = if rule.kinds.contains(&PathKind::Normal) {
                (0..graph.packages().len())
                    .map(PackageIndex::from_index)
                    .filter(|&package| {
                        let package = graph.package(package);
                        package.workspace_member && rule.targets().matches(package)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let analysis = analyse_graph(packages.rules(), &graph);
            prop_assert_eq!(
                &analysis.members,
                &members.iter().map(|&member| (0, member)).collect::<Vec<_>>()
            );
            let expected: Vec<Found> = analyse_graph(dependencies.rules(), &graph)
                .violations
                .iter()
                .filter(|violation| !members.contains(&violation.target))
                .map(|violation| Found {
                    caused_by: violation.caused_by.filter(|cause| !members.contains(cause)),
                    ..Found::from(violation)
                })
                .collect();
            let found: Vec<Found> = analysis.violations.iter().map(Found::from).collect();
            prop_assert_eq!(found, expected);
        }
    }
}
