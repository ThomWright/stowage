//! Forbid rules: which packages may not depend on which.

mod def;
mod entry;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::diagnostic::{ConfigError, GroupId};
use crate::graph::{EdgeKind, Package};
use crate::group::{Group, Groups, is_valid_name};

pub(crate) use def::{KnownViolationDef, RuleDef};
pub use entry::EntryLocation;
pub(crate) use entry::{Entries, KNOWN_VIOLATIONS_FILE};

/// No package in `from` may depend on a package in `to`.
#[derive(Debug)]
pub(crate) struct Rule {
    /// Identifies the rule in errors.
    pub(crate) name: String,
    /// The source packages. Only workspace members in it are checked.
    pub(crate) from: Group,
    /// The forbidden targets.
    pub(crate) to: Group,
    pub(crate) reach: Reach,
    /// The kinds of path forbidden by the rule. Paths of other kinds are allowed.
    pub(crate) kinds: BTreeSet<PathKind>,
    /// Why the dependency is forbidden, shown with every violation.
    pub(crate) reason: String,
    /// Sources allowed to depend on targets, despite the rule.
    pub(crate) entries: Entries,
}

/// What a rule says about a source package depending on another package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// The package isn't selected by the rule's `to`.
    Unselected,
    /// The source may not depend on the package.
    Forbidden,
    /// The package is selected by the rule's `to`, but the entry at this index allows the
    /// source to depend on it.
    Covered(usize),
}

/// How far a rule looks from each source package.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Reach {
    /// Only the source package's own dependencies.
    #[default]
    Direct,
    /// The source package's dependencies, and theirs, through any number of packages.
    Transitive,
}

/// How a target is built for the source package, judged by the path from one to the other.
///
/// Ordered from closest to furthest from shipped code: normal code is shipped, build code runs
/// on build machines, and dev code is only built for tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    /// Every edge on the path is a normal dependency, so the target is linked into the source
    /// package.
    Normal,
    /// The path doesn't start with a dev edge, and has at least one build edge, so the target
    /// only runs at build time.
    Build,
    /// The path starts with a dev edge, so the target only exists in the source package's tests,
    /// examples and benches.
    Dev,
}

impl PathKind {
    /// Returns the kind of a path made of just one edge of `kind`.
    pub(crate) fn of_edge(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::Normal => Self::Normal,
            EdgeKind::Build => Self::Build,
            EdgeKind::Dev => Self::Dev,
        }
    }
}

impl Rule {
    /// Returns whether `package` is a source of the rule: a workspace member selected by `from`.
    pub(crate) fn is_source(&self, package: &Package) -> bool {
        package.workspace_member && self.from.matches(package)
    }

    /// Returns what the rule says about `source` depending on `package`.
    pub(crate) fn target(&self, source: &Package, package: &Package) -> Target {
        if !self.to.matches(package) {
            Target::Unselected
        } else if let Some(index) = self.entries.find(source, package) {
            Target::Covered(index)
        } else {
            Target::Forbidden
        }
    }

    /// Validates a rule, adding each problem to `errors` in the order of the rule's keys. Returns
    /// the rule if it's valid, or `None` if it isn't, or refers to an invalid named group, whose
    /// errors are reported with the group.
    ///
    /// `groups` holds the named groups. `from` is checked against the workspace's `members`, and
    /// `allow` entries against its `packages`. `seen` holds the names of the rules before this
    /// one, and this rule's name is added to it.
    ///
    /// `allow` entries are checked only if the rule's sources and targets are known: if `from`
    /// and `to` are valid, and refer only to valid named groups.
    pub(crate) fn new(
        def: RuleDef,
        groups: &Groups,
        members: &[&Package],
        packages: &[Package],
        seen: &mut BTreeSet<String>,
        errors: &mut Vec<ConfigError>,
    ) -> Option<Self> {
        let RuleDef {
            name,
            from,
            to,
            reach,
            kinds,
            reason,
            allow,
        } = def;
        let errors_before = errors.len();
        if !is_valid_name(&name) {
            errors.push(ConfigError::InvalidRuleName { rule: name.clone() });
        }
        if !seen.insert(name.clone()) {
            errors.push(ConfigError::DuplicateRuleName { rule: name.clone() });
        }
        let mut selector = |def, key| {
            let id = GroupId::Inline {
                rule: name.clone(),
                key,
            };
            let group = Group::new(&id, def, &|name| groups.resolve(name), errors)?;
            if key == "from" || group.claims_members() {
                errors.extend(group.member_errors(&id, members));
            }
            Some(group)
        };
        let from = selector(from, "from");
        let to = selector(to, "to");
        if kinds.is_empty() {
            errors.push(ConfigError::EmptyKinds { rule: name.clone() });
        }
        if reason.trim().is_empty() {
            errors.push(ConfigError::EmptyReason { rule: name.clone() });
        }
        let (Some(from), Some(to)) = (from, to) else {
            return None;
        };
        let mut rule = Self {
            name,
            from,
            to,
            reach,
            kinds,
            reason,
            entries: Entries::default(),
        };
        match Entries::new(allow, &rule, packages) {
            Ok(entries) => rule.entries = entries,
            Err(mut allow_errors) => errors.append(&mut allow_errors),
        }
        (errors.len() == errors_before).then_some(rule)
    }

    /// Adds a known violation of this rule, after checking it against the rule's sources,
    /// targets and other entries among `packages`.
    ///
    /// # Errors
    ///
    /// Returns every problem found with the entry.
    pub(crate) fn add_known_violation(
        &mut self,
        def: KnownViolationDef,
        packages: &[Package],
    ) -> Result<(), Vec<ConfigError>> {
        let mut entries = std::mem::take(&mut self.entries);
        let added = entries.add_known(def, self, packages);
        self.entries = entries;
        added
    }
}
