//! Forbid rules: which crates may not depend on which.

mod def;
mod exception;
mod selector;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::diagnostic::ConfigError;
use crate::graph::Package;
use crate::group::{Groups, is_valid_name};

pub(crate) use def::{KnownViolationDef, RuleDef, SelectorDef};
pub use exception::ExceptionLocation;
pub(crate) use exception::{Exceptions, KNOWN_VIOLATIONS_FILE};
pub(crate) use selector::Selector;

/// No crate in `from` may depend on a crate in `to`.
#[derive(Debug)]
pub(crate) struct Rule {
    /// Identifies the rule in errors.
    pub(crate) name: String,
    /// The source crates. Only workspace members in it are checked.
    pub(crate) from: Selector,
    /// The forbidden targets.
    pub(crate) to: Selector,
    pub(crate) reach: Reach,
    /// The kinds of path forbidden by the rule. Paths of other kinds are allowed.
    pub(crate) kinds: BTreeSet<PathKind>,
    /// Why the dependency is forbidden, shown with every violation.
    pub(crate) reason: String,
    /// Sources allowed to depend on targets, despite the rule.
    pub(crate) exceptions: Exceptions,
}

/// What a rule says about a source crate depending on another crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// The crate isn't selected by the rule's `to`.
    Unselected,
    /// The source may not depend on the crate.
    Forbidden,
    /// The crate is selected by the rule's `to`, but the exception at this index allows the
    /// source to depend on it.
    Excepted(usize),
}

/// How far a rule looks from each source crate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Reach {
    /// Only the source crate's own dependencies.
    #[default]
    Direct,
    /// The source crate's dependencies, and theirs, through any number of crates.
    Transitive,
}

/// How a target is built for the source crate, judged by the path from one to the other.
///
/// Ordered from most to least serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    /// Every edge on the path is a normal dependency, so the target is linked into the source
    /// crate.
    Normal,
    /// The path doesn't start with a dev edge, and has at least one build edge, so the target
    /// only runs at build time.
    Build,
    /// The path starts with a dev edge, so the target only exists in the source crate's tests,
    /// examples and benches.
    Dev,
}

impl Rule {
    /// Whether `package` is a source of the rule: a workspace member selected by `from`.
    pub(crate) fn is_source(&self, groups: &Groups, package: &Package) -> bool {
        package.workspace_member && self.from.selects(groups, package)
    }

    /// What the rule says about `source` depending on `package`.
    pub(crate) fn target(&self, groups: &Groups, source: &Package, package: &Package) -> Target {
        if !self.to.selects(groups, package) {
            Target::Unselected
        } else if let Some(index) = self.exceptions.find(source, package) {
            Target::Excepted(index)
        } else {
            Target::Forbidden
        }
    }

    /// Validates a rule.
    ///
    /// `is_defined` says whether a group name was defined, even if its definition was invalid,
    /// so that an invalid group doesn't also cause an unknown-group error. `groups` holds the
    /// valid named groups. Inline groups are checked against the workspace's `members`, and
    /// `allow` entries against its `packages`. `seen` holds the names of the rules before this
    /// one, and this rule's name is added to it.
    ///
    /// `allow` entries are checked only if the rule's sources and targets are known: if `from`
    /// and `to` are valid, and refer only to valid named groups.
    ///
    /// # Errors
    ///
    /// Returns every problem found, in the order of the rule's keys.
    pub(crate) fn new(
        def: RuleDef,
        is_defined: impl Fn(&str) -> bool,
        groups: &Groups,
        members: &[&Package],
        packages: &[Package],
        seen: &mut BTreeSet<String>,
    ) -> Result<Self, Vec<ConfigError>> {
        let RuleDef {
            name,
            from,
            to,
            reach,
            kinds,
            reason,
            allow,
        } = def;
        let mut errors = Vec::new();
        if !is_valid_name(&name) {
            errors.push(ConfigError::InvalidRuleName { rule: name.clone() });
        }
        if !seen.insert(name.clone()) {
            errors.push(ConfigError::DuplicateRuleName { rule: name.clone() });
        }
        let mut selector =
            |def, key| Selector::new(def, &name, key, &is_defined, members, &mut errors);
        let from = selector(from, "from");
        let to = selector(to, "to");
        if kinds.is_empty() {
            errors.push(ConfigError::EmptyKinds { rule: name.clone() });
        }
        if reason.trim().is_empty() {
            errors.push(ConfigError::EmptyReason { rule: name.clone() });
        }
        let (Some(from), Some(to)) = (from, to) else {
            return Err(errors);
        };
        let mut rule = Self {
            name,
            from,
            to,
            reach,
            kinds,
            reason,
            exceptions: Exceptions::default(),
        };
        if rule.from.is_known(groups) && rule.to.is_known(groups) {
            match Exceptions::new(allow, &rule, groups, packages) {
                Ok(exceptions) => rule.exceptions = exceptions,
                Err(mut allow_errors) => errors.append(&mut allow_errors),
            }
        }
        if errors.is_empty() {
            Ok(rule)
        } else {
            Err(errors)
        }
    }
    /// Adds a known violation of this rule, after checking it against the rule's sources,
    /// targets and other exceptions among `packages`.
    ///
    /// # Errors
    ///
    /// Returns every problem found with the entry.
    pub(crate) fn add_known_violation(
        &mut self,
        def: KnownViolationDef,
        groups: &Groups,
        packages: &[Package],
    ) -> Result<(), Vec<ConfigError>> {
        let mut exceptions = std::mem::take(&mut self.exceptions);
        let added = exceptions.add_known(def, self, groups, packages);
        self.exceptions = exceptions;
        added
    }
}
