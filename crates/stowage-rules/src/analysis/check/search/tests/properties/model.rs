//! A reference model of the definition of a violation, as described on [`search_rule`], and
//! property tests comparing the search with it.
//!
//! The model applies the definition literally: it lists every path from the source, then checks
//! each one clause by clause. It shares no code with the search, so a mistake in one is unlikely
//! to be repeated in the other.

use super::*;
use crate::analysis::check::search::{RuleSearch, search_rule};
use crate::rule::Target;

/// A scenario, plus the targets which have an entry, in the order of their indexes.
#[derive(Debug)]
struct RuleScenario {
    scenario: Scenario,
    excepted: Vec<PackageIndex>,
}

impl RuleScenario {
    fn target(&self, package: PackageIndex) -> Target {
        if let Some(index) = self.excepted.iter().position(|&p| p == package) {
            Target::Covered(index)
        } else if self.scenario.targets.contains(&package) {
            Target::Forbidden
        } else {
            Target::Unselected
        }
    }

    fn search(&self) -> RuleSearch {
        search_rule(
            &resolution_on(self.scenario.platform, self.scenario.edges.iter().copied()),
            |package| self.target(package),
            |package| self.scenario.members.contains(&package),
            self.scenario.reach,
            &self.scenario.kinds,
        )
    }

    /// Works out the model's answer for the rule, with the entries in `excepted`.
    fn model(&self, excepted: &[PackageIndex]) -> Model {
        let forbidden = |package: PackageIndex| {
            self.scenario.targets.contains(&package) && !excepted.contains(&package)
        };
        // A path violates the rule if it ends at a forbidden package, its kind is checked by the
        // rule, and it's a single edge if the rule is direct.
        let violates = |path: &[Edge]| {
            forbidden(end(path))
                && self.scenario.kinds.contains(&kind_of(path))
                && (self.scenario.reach == Reach::Transitive || path.len() == 1)
        };
        let mut violations: BTreeMap<PackageIndex, Vec<Vec<Edge>>> = BTreeMap::new();
        for path in all_paths(&self.scenario.edges, self.scenario.source()) {
            if violates(&path) {
                violations.entry(end(&path)).or_default().push(path);
            }
        }
        // A way in is an edge on a violating path to the target, from a workspace member to the
        // target or to a package outside the workspace, with the kind of such edges closest to
        // shipped code.
        let is_member = |package| self.scenario.members.contains(&package);
        let mut ways_in: BTreeMap<PackageIndex, WaysIn> = BTreeMap::new();
        for (&target, paths) in &violations {
            let ways = ways_in.entry(target).or_default();
            for edge in paths.iter().flatten() {
                let (from, to) = (edge.from.package, edge.to.package);
                if is_member(from) && (!is_member(to) || to == target) {
                    ways.entry((from, to))
                        .and_modify(|kind| *kind = (*kind).min(edge.kind))
                        .or_insert(edge.kind);
                }
            }
        }
        Model {
            violations,
            ways_in,
        }
    }

    /// Finds each violation folded under another, by the definition on [`RuleSearch::folded`]: `T`
    /// is folded under `U` if `U` is another violation, and every violating path to `T` goes
    /// through `U` along a violating path to `U`. Of several such `U`, it's the one which isn't
    /// folded itself.
    fn folded(&self) -> BTreeMap<PackageIndex, PackageIndex> {
        let violations = self.model(&self.excepted).violations;
        // The other violations on every violating path to each target.
        let on_every_path: BTreeMap<PackageIndex, BTreeSet<PackageIndex>> = violations
            .iter()
            .map(|(&target, paths)| {
                let through = |path: &Vec<Edge>| -> BTreeSet<PackageIndex> {
                    (1..path.len())
                        .filter(|&length| self.scenario.kinds.contains(&kind_of(&path[..length])))
                        .map(|length| path[length - 1].to.package)
                        .filter(|package| *package != target && violations.contains_key(package))
                        .collect()
                };
                let mut common = through(&paths[0]);
                for path in &paths[1..] {
                    common = common.intersection(&through(path)).copied().collect();
                }
                (target, common)
            })
            .collect();
        on_every_path
            .iter()
            .filter_map(|(&target, under)| {
                let outermost = under
                    .iter()
                    .copied()
                    .find(|candidate| on_every_path[candidate].is_empty())?;
                Some((target, outermost))
            })
            .collect()
    }

    /// Finds the indexes of the entries used: those for a target which is a violation without
    /// the entry.
    fn used(&self) -> BTreeSet<usize> {
        (0..self.excepted.len())
            .filter(|&index| {
                let mut others = self.excepted.clone();
                let target = others.remove(index);
                self.model(&others).violations.contains_key(&target)
            })
            .collect()
    }
}

/// The violations found by the model: every violating path to each target, and the ways in to
/// each target.
struct Model {
    violations: BTreeMap<PackageIndex, Vec<Vec<Edge>>>,
    ways_in: BTreeMap<PackageIndex, WaysIn>,
}

/// Ranks a path by how close its kind is to shipped code, closest first, then its length: the order
/// a report prefers paths in.
fn rank(path: &[Edge]) -> (u8, usize) {
    let kind = match kind_of(path) {
        PathKind::Normal => 0,
        PathKind::Build => 1,
        PathKind::Dev => 2,
    };
    (kind, path.len())
}

/// Returns a path's kind: dev if it starts with a dev edge, otherwise build if it has a build edge,
/// otherwise normal.
fn kind_of(path: &[Edge]) -> PathKind {
    if path[0].kind == EdgeKind::Dev {
        PathKind::Dev
    } else if path.iter().any(|edge| edge.kind == EdgeKind::Build) {
        PathKind::Build
    } else {
        PathKind::Normal
    }
}

fn end(path: &[Edge]) -> PackageIndex {
    path[path.len() - 1].to.package
}

/// Lists every path from the source: at least one edge, and no node twice, except that the last
/// node may be the source's.
fn all_paths(edges: &BTreeSet<Edge>, source: Node) -> Vec<Vec<Edge>> {
    fn extend(
        edges: &BTreeSet<Edge>,
        source: Node,
        path: &mut Vec<Edge>,
        visited: &mut BTreeSet<Node>,
        paths: &mut Vec<Vec<Edge>>,
    ) {
        let at = path.last().map_or(source, |edge| edge.to);
        for edge in edges.iter().filter(|edge| edge.from == at) {
            let back_to_source = edge.to == source;
            if visited.contains(&edge.to) && !back_to_source {
                continue;
            }
            path.push(*edge);
            paths.push(path.clone());
            if !back_to_source {
                visited.insert(edge.to);
                extend(edges, source, path, visited, paths);
                visited.remove(&edge.to);
            }
            path.pop();
        }
    }
    let mut paths = Vec::new();
    extend(
        edges,
        source,
        &mut Vec::new(),
        &mut BTreeSet::from([source]),
        &mut paths,
    );
    paths
}

impl RuleScenario {
    /// Finds the targets which are violations, according to the model.
    fn violations(&self) -> BTreeSet<PackageIndex> {
        self.model(&self.excepted).violations.into_keys().collect()
    }

    fn with_scenario(&self, change: impl FnOnce(&mut Scenario)) -> Self {
        let mut scenario = self.scenario.clone();
        change(&mut scenario);
        RuleScenario {
            scenario,
            excepted: self.excepted.clone(),
        }
    }
}

/// Generates scenarios with entries for any of their targets.
fn rule_scenarios() -> impl Strategy<Value = RuleScenario> {
    scenarios()
        .prop_flat_map(|scenario| {
            let targets: Vec<_> = scenario.targets.iter().copied().collect();
            let len = targets.len();
            (Just(scenario), subsequence(targets, 0..=len))
        })
        .prop_map(|(scenario, excepted)| RuleScenario { scenario, excepted })
}

proptest! {
    /// The search reports a violation for exactly the targets the model does.
    #[test]
    fn the_violations_match_the_model(rule in rule_scenarios()) {
        let found = rule.search();
        let model = rule.model(&rule.excepted);
        prop_assert_eq!(
            found.violations.keys().collect::<Vec<_>>(),
            model.violations.keys().collect::<Vec<_>>()
        );
    }

    /// Each reported path violates the rule, has the kind the model gives it, and is as close to
    /// shipped code and as short as the best violating path to its target.
    #[test]
    fn each_reported_path_is_a_best_violating_path(rule in rule_scenarios()) {
        let found = rule.search();
        let model = rule.model(&rule.excepted);
        for (target, path) in &found.violations {
            let Some(paths) = model.violations.get(target) else { continue };
            prop_assert!(paths.contains(&path.edges), "{:?} doesn't violate the rule", path.edges);
            prop_assert_eq!(path.kind, kind_of(&path.edges));
            let best = paths.iter().map(|path| rank(path)).min();
            prop_assert_eq!(Some(rank(&path.edges)), best);
        }
    }

    /// The search finds exactly the ways in to each target given by the model, so a report
    /// never lists a member which doesn't bring the target in, or leaves one out.
    #[test]
    fn the_ways_in_match_the_model(rule in rule_scenarios()) {
        prop_assert_eq!(rule.search().ways_in, rule.model(&rule.excepted).ways_in);
    }

    /// The search folds exactly the violations folded by the model, under the same violation.
    #[test]
    fn the_folded_violations_match_the_model(rule in rule_scenarios()) {
        prop_assert_eq!(rule.search().folded, rule.folded());
    }

    /// The search finds exactly the entries used, according to the model.
    #[test]
    fn the_used_entries_match_the_model(rule in rule_scenarios()) {
        prop_assert_eq!(rule.search().used, rule.used());
    }
}

// Properties of the definition itself, checked on the model. Each says how a report changes when
// a rule or the workspace changes, so that a change never has a surprising effect elsewhere.
proptest! {
    /// An entry for a target removes the violation for that target, and no other.
    #[test]
    fn an_entry_removes_only_its_own_violation(
        rule in rule_scenarios(),
        pick in any::<prop::sample::Index>(),
    ) {
        let unexcepted: Vec<_> = rule
            .scenario
            .targets
            .iter()
            .filter(|target| !rule.excepted.contains(target))
            .copied()
            .collect();
        // Rejecting these cases instead would reject too many for proptest.
        if unexcepted.is_empty() {
            return Ok(());
        }
        let target = *pick.get(&unexcepted);
        let mut excepted = rule.excepted.clone();
        excepted.push(target);
        let more = RuleScenario { scenario: rule.scenario.clone(), excepted };
        let mut expected = rule.violations();
        expected.remove(&target);
        prop_assert_eq!(more.violations(), expected);
    }

    /// Removing a dependency never adds a violation.
    #[test]
    fn removing_an_edge_never_adds_a_violation(
        rule in rule_scenarios(),
        pick in any::<prop::sample::Index>(),
    ) {
        let edges: Vec<_> = rule.scenario.edges.iter().copied().collect();
        if edges.is_empty() {
            return Ok(());
        }
        let fewer = rule.with_scenario(|scenario| {
            scenario.edges.remove(pick.get(&edges));
        });
        prop_assert!(fewer.violations().is_subset(&rule.violations()));
    }

    /// Forbidding another package never removes a violation.
    #[test]
    fn adding_a_target_never_removes_a_violation(
        rule in rule_scenarios(),
        package in 0..MAX_PACKAGES,
    ) {
        let more = rule.with_scenario(|scenario| {
            scenario.targets.insert(at(package));
        });
        prop_assert!(rule.violations().is_subset(&more.violations()));
    }

    /// Checking another kind of path never removes a violation.
    #[test]
    fn adding_a_kind_never_removes_a_violation(
        rule in rule_scenarios(),
        kind in select(ALL_KINDS.to_vec()),
    ) {
        let more = rule.with_scenario(|scenario| {
            scenario.kinds.insert(kind);
        });
        prop_assert!(rule.violations().is_subset(&more.violations()));
    }
}
