//! Problems found in a config's files: `stowage.toml`, and `stowage-violations.toml` if there is
//! one.
//!
//! An error makes a config invalid, so none of its rules are checked. A warning points out
//! something which is probably a mistake, such as a group no rule uses, but the rules are still
//! checked.

use std::fmt;
use std::ops::Range;

/// Every problem found in a config, one per line when displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigErrors(pub(crate) Vec<ConfigError>);

/// A problem with a config that stops it being used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// A config file isn't valid TOML, or doesn't have the structure of one: an unknown key, a
    /// value of the wrong type, or a missing required key.
    #[error(transparent)]
    Schema(SchemaError),

    /// A group name contains something other than letters, digits, `-` and `_`.
    #[error("group name `{group}` may only contain letters, digits, `-` and `_`")]
    InvalidGroupName {
        /// The group's name.
        group: String,
    },

    /// A name pattern contains a character that can't appear in a package name and isn't a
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

    /// A name pattern starts with `!`, as other tools write negation. Stowage leaves packages out
    /// of a group with `except`.
    #[error(
        "{group}: name pattern `{pattern}` starts with `!`, but a `!` prefix doesn't negate; to leave packages out of a group, use `except`"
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

    /// A group's `version` isn't a version requirement, as written in a `Cargo.toml`.
    #[error("{group}: `{version}` isn't a valid version requirement: {problem}")]
    InvalidVersion {
        /// The group.
        group: GroupId,
        /// The requirement as written.
        version: String,
        /// What's wrong with it.
        problem: String,
    },

    /// A group's `name`, or a rule's list of package names, is an empty list, so the group would
    /// match nothing.
    #[error("{group}: the list of package names is empty, so it would match nothing")]
    EmptyNameList {
        /// The group.
        group: GroupId,
    },

    /// A group's `except` is an empty list, so it leaves nothing out.
    #[error("{group}: `except` is an empty list, so it leaves nothing out; remove it")]
    EmptyExceptList {
        /// The group.
        group: GroupId,
    },

    /// A group's `except` is a table with none of `name`, `version`, `group`, `workspace` and `bin`, so it
    /// would leave out every package.
    #[error(
        "{group}: `except` has no `name`, `version`, `group`, `workspace` or `bin`, so it would leave out every package"
    )]
    ExceptHasNoConditions {
        /// The group.
        group: GroupId,
    },

    /// A group has none of `name`, `version`, `group`, `workspace` and `bin`, so it would match every
    /// package.
    #[error(
        "{group} has no `name`, `version`, `group`, `workspace` or `bin`, so it would match every package; for every workspace member, write `{{ workspace = true }}`"
    )]
    GroupHasNoConditions {
        /// The group.
        group: GroupId,
    },

    /// A group with `workspace = true`, or a rule's `from`, doesn't match any workspace member.
    #[error("{group} doesn't match any workspace member; was a package renamed?")]
    GroupMatchesNoMembers {
        /// The group.
        group: GroupId,
    },

    /// A named group referred to by a group with `workspace = true`, or by a rule's `from`,
    /// holds none of the workspace members meeting the referring group's `workspace`,
    /// `bin` and `version` conditions, so it has no effect. Reported only when the referring group as a whole
    /// matches at least one member.
    #[error(
        "{group}: group `{name}` doesn't hold any workspace member in the group; is it the right group?"
    )]
    ReferenceMatchesNoMembers {
        /// The group with the reference.
        group: GroupId,
        /// The name of the group referred to.
        name: String,
    },

    /// A name pattern in a group with `workspace = true`, or in a rule's `from`, doesn't match any
    /// of the workspace members meeting the group's `workspace`, `bin` and `version` conditions, so it has no
    /// effect. It's most likely misspelt. Reported only when the group as a whole matches at least
    /// one member.
    #[error(
        "{group}: name pattern `{pattern}` doesn't match any workspace member in the group; is it misspelt?"
    )]
    PatternMatchesNoMembers {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
    },

    /// An `except` pattern in a group with `workspace = true`, or in a rule's `from`, doesn't match
    /// any of the workspace members meeting the group's other conditions, so it leaves nothing out.
    /// It's most likely misspelt. Reported only when the group as a whole matches at least one
    /// member.
    #[error(
        "{group}: `except` pattern `{pattern}` doesn't leave out any workspace member in the group; is it misspelt?"
    )]
    ExceptMatchesNoMembers {
        /// The group the pattern is in.
        group: GroupId,
        /// The pattern as written.
        pattern: String,
    },

    /// A group named in the `except` of a group with `workspace = true`, or of a rule's `from`,
    /// doesn't leave out any workspace member in the group, so it's most likely the wrong group.
    /// Reported only when the group as a whole matches at least one member.
    #[error(
        "{group}: `except` group `{name}` doesn't leave out any workspace member in the group; is it the right group?"
    )]
    ExceptReferenceMatchesNoMembers {
        /// The group the `except` is in.
        group: GroupId,
        /// The name of the group left out.
        name: String,
    },

    /// The `except` of a group with `workspace = true`, or of a rule's `from`, leaves out no
    /// workspace member in the group, so it has no effect. Reported for an `except` table with no
    /// name patterns or group names, and for an `except` inside an `except` table, each of which
    /// is checked as a whole. Reported only when the group as a whole matches at least one
    /// member.
    #[error(
        "{group}: `except` doesn't leave out any workspace member in the group, so it has no effect"
    )]
    ExceptLeavesOutNoMembers {
        /// The group the `except` is in.
        group: GroupId,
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

    /// A group, or a rule's `from` or `to`, refers to a group which isn't defined.
    #[error("{group} refers to unknown group `{name}`")]
    UnknownGroup {
        /// The group with the reference.
        group: GroupId,
        /// The group name as referred to.
        name: String,
    },

    /// A group's `group`, or a rule's `from` or `to`, is an empty list of named groups, so it
    /// would match nothing.
    #[error("{group}: the list of groups is empty, so it would match nothing")]
    EmptyGroupList {
        /// The group.
        group: GroupId,
    },

    /// Named groups refer to each other in a cycle, or a group refers to itself, so what they
    /// match is undefined.
    #[error("{}", cycle_message(groups))]
    GroupCycle {
        /// The groups on the cycle, in name order.
        groups: Vec<String>,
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

    /// An `allow` entry's `to` isn't a package forbidden by the rule.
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

    /// A known violation names a rule the config doesn't have.
    #[error("known violation `{from}` → `{to}` is for an unknown rule, `{rule}`")]
    KnownViolationUnknownRule {
        /// The rule's name, as written.
        rule: String,
        /// The entry's `from` or `brought-in-by`, as written.
        from: String,
        /// The entry's `to` or `package`, as written.
        to: String,
    },

    /// A known violation of a package rule has `from` and `to`, which are for dependency rules.
    #[error(
        "rule `{rule}`: known violation `{from}` → `{to}`: a rule with `packages` needs `package` and `brought-in-by`, not `from` and `to`"
    )]
    KnownViolationNeedsPackage {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// A known violation of a dependency rule has `package` and `brought-in-by`, which are for
    /// package rules.
    #[error(
        "rule `{rule}`: known violation of `{package}` brought in by `{brought_in_by}`: a rule with `from` and `to` needs `from` and `to`, not `package` and `brought-in-by`"
    )]
    KnownViolationNeedsFromAndTo {
        /// The rule's name.
        rule: String,
        /// The entry's `package`, as written.
        package: String,
        /// The entry's `brought-in-by`, as written.
        brought_in_by: String,
    },

    /// A known violation's `brought-in-by` isn't a workspace member.
    #[error(
        "rule `{rule}`: known violation of `{package}` brought in by `{brought_in_by}`: `{brought_in_by}` isn't a workspace member"
    )]
    KnownViolationBroughtInByNotMember {
        /// The rule's name.
        rule: String,
        /// The entry's `package`, as written.
        package: String,
        /// The entry's `brought-in-by`, as written.
        brought_in_by: String,
    },

    /// A known violation's `from` isn't a workspace member checked by its rule.
    #[error(
        "rule `{rule}`: known violation `{from}` → `{to}`: `{from}` isn't one of the rule's sources"
    )]
    KnownViolationFromNotSource {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// A known violation's `to` isn't a package forbidden by its rule.
    #[error("rule `{rule}`: known violation `{from}` → `{to}`: `{to}` isn't forbidden by the rule")]
    KnownViolationToNotTarget {
        /// The rule's name.
        rule: String,
        /// The entry's `from` or `brought-in-by`, as written.
        from: String,
        /// The entry's `to` or `package`, as written.
        to: String,
    },

    /// A known violation is also in its rule's `allow`. An entry is either intended or debt,
    /// not both.
    #[error(
        "rule `{rule}`: known violation `{from}` → `{to}` is also in the rule's `allow`; keep it in one: `allow` if it's intended, or here if it's debt"
    )]
    KnownViolationAlsoAllowed {
        /// The rule's name.
        rule: String,
        /// The entry's `from`, as written.
        from: String,
        /// The entry's `to`, as written.
        to: String,
    },

    /// Two known violations are for the same rule, source and target, comparing names as groups
    /// do. Reported for each entry after the first.
    #[error("rule `{rule}`: more than one known violation for `{from}` → `{to}`")]
    DuplicateKnownViolation {
        /// The rule's name.
        rule: String,
        /// The entry's `from` or `brought-in-by`, as written.
        from: String,
        /// The entry's `to` or `package`, as written.
        to: String,
    },

    /// A known violation's `reason` is given, but empty or only whitespace.
    #[error(
        "rule `{rule}`: known violation `{from}` → `{to}` has an empty `reason`; say why, or leave it out"
    )]
    EmptyKnownViolationReason {
        /// The rule's name.
        rule: String,
        /// The entry's `from` or `brought-in-by`, as written.
        from: String,
        /// The entry's `to` or `package`, as written.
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
    /// A group written in a rule: a package name, a list of them, or an inline group.
    Inline {
        /// The rule's name.
        rule: String,
        /// `packages`, `from` or `to`.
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

/// A config file isn't valid TOML, or doesn't have the structure of one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(transparent)]
pub struct SchemaError(pub(crate) toml::de::Error);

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

/// Returns the message for a [`ConfigError::GroupCycle`] on `groups`.
fn cycle_message(groups: &[String]) -> String {
    let names: Vec<String> = groups.iter().map(|group| format!("`{group}`")).collect();
    match names.as_slice() {
        [] => "groups refer to each other in a cycle".to_owned(),
        [group] => format!("group {group} refers to itself"),
        [init @ .., last] => format!("groups {} and {last} refer to each other", init.join(", ")),
    }
}

impl ConfigError {
    /// Returns the name of the `[groups]` group containing the error, if any. Errors in a rule have
    /// none, even if they're about a group in the rule.
    pub(crate) fn group(&self) -> Option<&str> {
        match self {
            Self::InvalidGroupName { group } => Some(group),
            Self::InvalidPattern { group, .. }
            | Self::InvalidVersion { group, .. }
            | Self::PrefixNegation { group, .. }
            | Self::EmptyPattern { group }
            | Self::EmptyNameList { group }
            | Self::EmptyExceptList { group }
            | Self::ExceptHasNoConditions { group }
            | Self::GroupHasNoConditions { group }
            | Self::GroupMatchesNoMembers { group }
            | Self::ReferenceMatchesNoMembers { group, .. }
            | Self::PatternMatchesNoMembers { group, .. }
            | Self::ExceptMatchesNoMembers { group, .. }
            | Self::ExceptReferenceMatchesNoMembers { group, .. }
            | Self::ExceptLeavesOutNoMembers { group }
            | Self::UnknownGroup { group, .. }
            | Self::EmptyGroupList { group } => match group {
                GroupId::Named(name) => Some(name),
                GroupId::Inline { .. } => None,
            },
            Self::GroupCycle { groups } => groups.first().map(String::as_str),
            Self::Schema(_)
            | Self::InvalidRuleName { .. }
            | Self::DuplicateRuleName { .. }
            | Self::EmptyKinds { .. }
            | Self::EmptyReason { .. }
            | Self::AllowFromNotSource { .. }
            | Self::AllowToNotTarget { .. }
            | Self::EmptyAllowReason { .. }
            | Self::DuplicateAllow { .. }
            | Self::KnownViolationUnknownRule { .. }
            | Self::KnownViolationNeedsPackage { .. }
            | Self::KnownViolationNeedsFromAndTo { .. }
            | Self::KnownViolationBroughtInByNotMember { .. }
            | Self::KnownViolationFromNotSource { .. }
            | Self::KnownViolationToNotTarget { .. }
            | Self::KnownViolationAlsoAllowed { .. }
            | Self::DuplicateKnownViolation { .. }
            | Self::EmptyKnownViolationReason { .. } => None,
        }
    }
}

impl SchemaError {
    /// Returns where the problem is in the config file, as a byte range, if it's known.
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
