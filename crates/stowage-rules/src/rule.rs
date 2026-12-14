//! Forbid rules: which crates may not depend on which.

mod def;
mod selector;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::config::ConfigError;
use crate::graph::Package;
use crate::group::{Groups, is_valid_name};

pub(crate) use def::{RuleDef, SelectorDef};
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

    /// Whether the rule forbids sources from depending on `package`: whether `to` selects it.
    pub(crate) fn forbids(&self, groups: &Groups, package: &Package) -> bool {
        self.to.selects(groups, package)
    }

    /// Validates a rule.
    ///
    /// `is_defined` says whether a group name was defined, even if its definition was invalid,
    /// so that an invalid group doesn't also cause an unknown-group error. Inline groups are
    /// checked against the workspace's `members`. `seen` holds the names of the rules before this
    /// one, and this rule's name is added to it.
    ///
    /// # Errors
    ///
    /// Returns every problem found, in the order of the rule's keys.
    pub(crate) fn new(
        def: RuleDef,
        is_defined: impl Fn(&str) -> bool,
        members: &[&Package],
        seen: &mut BTreeSet<String>,
    ) -> Result<Self, Vec<ConfigError>> {
        let RuleDef {
            name,
            from,
            to,
            reach,
            kinds,
            reason,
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
        match (from, to) {
            (Some(from), Some(to)) if errors.is_empty() => Ok(Self {
                name,
                from,
                to,
                reach,
                kinds,
                reason,
            }),
            _ => Err(errors),
        }
    }
}
