//! A Stowage config (`stowage.toml`): its groups and rules, validated against a workspace.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::check::{self, Report};
use crate::diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
use crate::graph::{Graph, Package};
use crate::group::{GroupDef, Groups};
use crate::rule::{Rule, RuleDef};

/// The groups and rules of a config, validated against a workspace.
#[derive(Debug)]
pub struct Config {
    groups: Groups,
    rules: Vec<Rule>,
    warnings: Vec<ConfigWarning>,
}

/// A config file as written, before validation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigDef {
    #[serde(default)]
    groups: BTreeMap<String, GroupDef>,
    #[serde(default)]
    forbid: Vec<RuleDef>,
}

impl Config {
    /// Parses a config and validates it against `graph`.
    ///
    /// # Errors
    ///
    /// If the config isn't valid TOML or doesn't have the structure of a config, returns that one
    /// error. Otherwise returns every problem found: errors in named groups first, ordered by
    /// group name, then errors in rules, in the order the rules are written.
    pub fn parse(source: &str, graph: &Graph) -> Result<Self, ConfigErrors> {
        let ConfigDef { groups, forbid } = toml::from_str(source)
            .map_err(|error| ConfigErrors(vec![ConfigError::Schema(SchemaError(error))]))?;

        let members: Vec<&Package> = graph
            .packages()
            .iter()
            .filter(|package| package.workspace_member)
            .collect();
        // Invalid groups are still treated as defined, so rules using them don't get a second
        // error.
        let defined: BTreeSet<String> = groups.keys().cloned().collect();
        let references = References::of(&forbid);
        let (groups, mut errors) = Groups::new(groups);
        for (name, group) in groups.iter() {
            errors.extend(group.member_errors(
                &GroupId::Named(name.to_owned()),
                references.sources.contains(name),
                &members,
            ));
        }
        // Stable, so each group's own errors stay in order.
        errors.sort_by(|a, b| a.group().cmp(&b.group()));

        let mut rules = Vec::new();
        let mut seen = BTreeSet::new();
        for def in forbid {
            let rule = Rule::new(
                def,
                |group| defined.contains(group),
                &groups,
                &members,
                graph.packages(),
                &mut seen,
            );
            match rule {
                Ok(rule) => rules.push(rule),
                Err(mut rule_errors) => errors.append(&mut rule_errors),
            }
        }
        if !errors.is_empty() {
            return Err(ConfigErrors(errors));
        }

        let warnings = warnings(&groups, &rules, &references);
        Ok(Self {
            groups,
            rules,
            warnings,
        })
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Checks every rule against `graph`, which should be the graph the config was validated
    /// against.
    ///
    /// Each rule is checked from each of its source crates in turn, with all of the source's own
    /// features on, as described on [`Graph`].
    pub fn check(&self, graph: &Graph) -> Report {
        check::check(&self.groups, &self.rules, &self.warnings, graph)
    }
}

/// The named groups used by a config's rules.
struct References {
    /// Used in a `from`.
    sources: BTreeSet<String>,
    /// Used in a `from` or a `to`.
    used: BTreeSet<String>,
}

impl References {
    fn of(rules: &[RuleDef]) -> Self {
        let mut references = Self {
            sources: BTreeSet::new(),
            used: BTreeSet::new(),
        };
        for rule in rules {
            references
                .sources
                .extend(rule.from().groups().iter().cloned());
            references.used.extend(rule.from().groups().iter().cloned());
            references.used.extend(rule.to().groups().iter().cloned());
        }
        references
    }
}

fn warnings(groups: &Groups, rules: &[Rule], references: &References) -> Vec<ConfigWarning> {
    let mut warnings: Vec<ConfigWarning> = groups
        .iter()
        .filter(|(name, _)| !references.used.contains(*name))
        .map(|(name, _)| ConfigWarning::UnusedGroup {
            group: name.to_owned(),
        })
        .collect();
    if rules.is_empty() {
        warnings.push(ConfigWarning::NoRules);
    }
    warnings
}
