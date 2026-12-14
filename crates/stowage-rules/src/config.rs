//! A Stowage config (`stowage.toml`): its groups and rules, validated against a workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use serde::Deserialize;

use crate::check::{self, Report};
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

/// Every problem found in a config, one per line when displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigErrors(Vec<ConfigError>);

/// A problem with a config that stops it being used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The config isn't valid TOML, or doesn't have the structure of a config: an unknown key, a
    /// value of the wrong type, or a missing required key.
    #[error(transparent)]
    Schema(SchemaError),

    /// A group name contains something other than letters, digits, `-` and `_`.
    #[error("group name `{group}` may only contain letters, digits, `-` and `_`")]
    InvalidGroupName {
        /// The group's name.
        group: String,
    },

    /// A name pattern contains a character that can't appear in a crate name and isn't a
    /// wildcard.
    #[error(
        "{group}: name pattern `{pattern}` contains `{character}`; patterns may only contain letters, digits, `-`, `_`, `*` and `?`"
    )]
    InvalidPattern {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
        /// The first character not allowed.
        character: char,
    },

    /// A name pattern starts with `!`, as other tools write negation. Stowage leaves crates out
    /// of a group with `except`.
    #[error(
        "{group}: name pattern `{pattern}` starts with `!`, but a `!` prefix doesn't negate; to leave crates out of a group, use `except`"
    )]
    PrefixNegation {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
    },

    /// A name pattern is an empty string.
    #[error("{group}: name pattern is empty")]
    EmptyPattern {
        /// The group the pattern is in.
        group: GroupId,
    },

    /// A group's `name`, or a rule's list of crate names, is an empty list, so the group would
    /// match nothing.
    #[error("{group}: the list of crate names is empty, so it would match nothing")]
    EmptyNameList {
        /// The group.
        group: GroupId,
    },

    /// A group's `except` is an empty list, so it leaves nothing out.
    #[error("{group}: `except` is an empty list; remove it to leave nothing out")]
    EmptyExceptList {
        /// The group.
        group: GroupId,
    },

    /// A group has none of `name`, `workspace` and `bin`, so it would match every package.
    #[error(
        "{group} has no `name`, `workspace` or `bin`, so it would match every package; for every workspace member, write `{{ workspace = true }}`"
    )]
    GroupHasNoConditions {
        /// The group.
        group: GroupId,
    },

    /// A group which selects workspace members matches none. A group selects members if it has
    /// `workspace = true`, or a rule uses it in `from`.
    #[error("{group} matches no workspace member; was a crate renamed?")]
    GroupMatchesNoMembers {
        /// The group.
        group: GroupId,
    },

    /// A name pattern in a group which selects workspace members matches none of the members
    /// meeting the group's `workspace` and `bin` conditions, so it has no effect. It's most
    /// likely misspelt. Reported only when the group as a whole matches at least one member.
    #[error(
        "{group}: name pattern `{pattern}` matches no workspace member in the group; is it misspelt?"
    )]
    PatternMatchesNoMembers {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
    },

    /// An `except` pattern in a group which selects workspace members matches none of the
    /// members meeting the group's other conditions, so it leaves nothing out. It's most likely
    /// misspelt. Reported only when the group as a whole matches at least one member.
    #[error(
        "{group}: `except` pattern `{pattern}` leaves out no workspace member in the group; is it misspelt?"
    )]
    ExceptMatchesNoMembers {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
    },

    /// A rule name contains something other than letters, digits, `-` and `_`.
    #[error("rule name `{rule}` may only contain letters, digits, `-` and `_`")]
    InvalidRuleName {
        /// The rule's name.
        rule: String,
    },

    /// Two rules have the same name. Reported for each rule after the first.
    #[error("rule name `{rule}` is used by more than one rule")]
    DuplicateRuleName {
        /// The rule's name.
        rule: String,
    },

    /// A rule refers to a group that isn't defined.
    #[error("rule `{rule}` refers to unknown group `{group}`")]
    UnknownGroup {
        /// The rule's name.
        rule: String,
        /// The group name as referred to.
        group: String,
    },

    /// A rule's `from` or `to` refers to an empty list of named groups, so the rule would check
    /// nothing.
    #[error("rule `{rule}`: `{key}` is an empty list of groups, so the rule would check nothing")]
    EmptyGroupList {
        /// The rule's name.
        rule: String,
        /// `from` or `to`.
        key: &'static str,
    },

    /// A rule's `kinds` is empty, so the rule would check nothing.
    #[error("rule `{rule}`: `kinds` is empty, so the rule would check nothing")]
    EmptyKinds {
        /// The rule's name.
        rule: String,
    },

    /// A rule's `reason` is empty or only whitespace.
    #[error("rule `{rule}` has an empty `reason`; say why the dependency is forbidden")]
    EmptyReason {
        /// The rule's name.
        rule: String,
    },

    /// An `allow` entry's `from` isn't a workspace member checked by the rule.
    #[error(
        "rule `{rule}`: `allow` entry for `{from}` → `{to}`: `{from}` isn't one of the rule's sources"
    )]
    AllowFromNotSource {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// An `allow` entry's `to` isn't a crate forbidden by the rule.
    #[error(
        "rule `{rule}`: `allow` entry for `{from}` → `{to}`: `{to}` isn't forbidden by the rule"
    )]
    AllowToNotTarget {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// An `allow` entry's `reason` is empty or only whitespace.
    #[error(
        "rule `{rule}`: `allow` entry for `{from}` → `{to}` has an empty `reason`; say why the dependency is allowed"
    )]
    EmptyAllowReason {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// Two of a rule's `allow` entries are for the same source and target, comparing names as
    /// groups do. Reported for each entry after the first.
    #[error("rule `{rule}`: `allow` has more than one entry for `{from}` → `{to}`")]
    DuplicateAllow {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },
}

/// The group a [`ConfigError`] is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum GroupId {
    /// A group defined in `[groups]`, by its name.
    Named(String),
    /// A group written in a rule: a crate name, a list of them, or an inline group.
    Inline {
        /// The rule's name.
        rule: String,
        /// `from` or `to`.
        key: &'static str,
    },
}

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name) => write!(f, "group `{name}`"),
            Self::Inline { rule, key } => write!(f, "`{key}` of rule `{rule}`"),
        }
    }
}

/// The config isn't valid TOML, or doesn't have the structure of a config.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(transparent)]
pub struct SchemaError(toml::de::Error);

/// Something in a config that is probably a mistake, but doesn't stop it being used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigWarning {
    /// A group defined in `[groups]` isn't used by any rule. It's most likely left over from a
    /// rule that was removed, or meant for a rule that refers to another group by mistake.
    #[error("group `{group}` isn't used by any rule")]
    UnusedGroup {
        /// The group's name.
        group: String,
    },

    /// The config has no rules, so it checks nothing.
    #[error("the config has no `[[forbid]]` rules, so it checks nothing")]
    NoRules,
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

impl ConfigError {
    /// The name of the `[groups]` group containing the error, if any.
    /// Errors in a rule have none, even if they're about a group in the rule.
    fn group(&self) -> Option<&str> {
        match self {
            Self::InvalidGroupName { group } => Some(group),
            Self::InvalidPattern { group, .. }
            | Self::PrefixNegation { group, .. }
            | Self::EmptyPattern { group }
            | Self::EmptyNameList { group }
            | Self::EmptyExceptList { group }
            | Self::GroupHasNoConditions { group }
            | Self::GroupMatchesNoMembers { group }
            | Self::PatternMatchesNoMembers { group, .. }
            | Self::ExceptMatchesNoMembers { group, .. } => match group {
                GroupId::Named(name) => Some(name),
                GroupId::Inline { .. } => None,
            },
            Self::Schema(_)
            | Self::InvalidRuleName { .. }
            | Self::DuplicateRuleName { .. }
            | Self::UnknownGroup { .. }
            | Self::EmptyGroupList { .. }
            | Self::EmptyKinds { .. }
            | Self::EmptyReason { .. }
            | Self::AllowFromNotSource { .. }
            | Self::AllowToNotTarget { .. }
            | Self::EmptyAllowReason { .. }
            | Self::DuplicateAllow { .. } => None,
        }
    }
}

impl SchemaError {
    /// Where the problem is in the config, as a byte range, if it's known.
    pub fn span(&self) -> Option<Range<usize>> {
        self.0.span()
    }
}

impl ConfigErrors {
    /// Every problem found.
    pub fn iter(&self) -> std::slice::Iter<'_, ConfigError> {
        self.0.iter()
    }
}

impl IntoIterator for ConfigErrors {
    type Item = ConfigError;
    type IntoIter = std::vec::IntoIter<ConfigError>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a ConfigErrors {
    type Item = &'a ConfigError;
    type IntoIter = std::slice::Iter<'a, ConfigError>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl std::error::Error for ConfigErrors {}

impl fmt::Display for ConfigErrors {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, error) in self.0.iter().enumerate() {
            if index > 0 {
                writeln!(formatter)?;
            }
            write!(formatter, "{error}")?;
        }
        Ok(())
    }
}
