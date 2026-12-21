//! A rule's entries: its `allow` entries and known violations. Each lets a source package depend
//! on a target package, or a workspace member bring in a forbidden package, despite the rule.

use super::def::{AllowDef, KnownViolationDef};
use super::{Rule, Shape};
use crate::diagnostic::ConfigError;
use crate::graph::Package;
use crate::group::normalise;

/// A rule's entries: its `allow` entries in the order they're written, then its known
/// violations in the order they're written.
#[derive(Debug, Default)]
pub(crate) struct Entries(Vec<Entry>);

/// An `allow` entry or known violation of a rule. Covers every version and origin of its packages.
///
/// - For a dependency rule, the source package `from` may depend on the target package `to`, through
///   any path.
/// - For a package rule, the workspace member `from` may bring in the package `to`, through its own
///   dependencies outside the workspace, or by depending on it directly. Any workspace member may
///   then depend on it through `from`.
#[derive(Debug)]
pub(crate) struct Entry {
    /// The name of the source package, or of the workspace member, as written.
    pub(crate) from: String,
    /// The name of the target or forbidden package, as written.
    pub(crate) to: String,
    pub(crate) location: EntryLocation,
    /// The source and target names, normalised as in groups.
    key: (String, String),
}

/// Where an entry is written, which says whether it's intended or debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntryLocation {
    /// In the rule's `allow`, in `stowage.toml`: an intended part of the design.
    Allow,
    /// In `stowage-violations.toml`: debt, such as violations from before the rule was adopted.
    KnownViolations,
}

/// Returns whether an entry's packages make sense for a rule: (whether `from` names one of the
/// rule's sources, whether `to` names one of its targets), among `packages`.
fn names_make_sense(rule: &Rule, packages: &[Package], from: &str, to: &str) -> (bool, bool) {
    let named = |name: &str| {
        let name = normalise(name);
        packages
            .iter()
            .filter(move |package| normalise(package.name()) == name)
    };
    (
        named(from).any(|package| rule.is_source(package)),
        named(to).any(|package| rule.targets().matches(package)),
    )
}

impl Entries {
    /// Validates a rule's `allow` entries against its sources and targets among `packages`.
    ///
    /// # Errors
    ///
    /// Returns every problem found, in the order of the entries.
    pub(super) fn new(
        defs: Vec<AllowDef>,
        rule: &Rule,
        packages: &[Package],
    ) -> Result<Self, Vec<ConfigError>> {
        let mut errors = Vec::new();
        let mut entries = Self::default();
        for AllowDef { from, to, reason } in defs {
            let rule_name = || rule.name.clone();
            let (from_ok, to_ok) = names_make_sense(rule, packages, &from, &to);
            if !from_ok {
                errors.push(ConfigError::AllowFromNotSource {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            if !to_ok {
                errors.push(ConfigError::AllowToNotTarget {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            if reason.trim().is_empty() {
                errors.push(ConfigError::EmptyAllowReason {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            let entry = Entry::new(from, to, EntryLocation::Allow);
            if entries.find_key(&entry.key).is_some() {
                errors.push(ConfigError::DuplicateAllow {
                    rule: rule_name(),
                    from: entry.from.clone(),
                    to: entry.to.clone(),
                });
            }
            entries.0.push(entry);
        }
        if errors.is_empty() {
            Ok(entries)
        } else {
            Err(errors)
        }
    }

    /// Validates a known violation of `rule` against its sources, targets and other entries,
    /// and adds it.
    ///
    /// # Errors
    ///
    /// Returns every problem found with the entry.
    pub(super) fn add_known(
        &mut self,
        def: KnownViolationDef,
        rule: &Rule,
        packages: &[Package],
    ) -> Result<(), Vec<ConfigError>> {
        let KnownViolationDef {
            from, to, reason, ..
        } = def;
        let mut errors = Vec::new();
        let rule_name = || rule.name.clone();
        let (from_ok, to_ok) = names_make_sense(rule, packages, &from, &to);
        if !from_ok {
            errors.push(match rule.shape {
                Shape::Dependencies { .. } => ConfigError::KnownViolationFromNotSource {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                },
                Shape::Packages(_) => ConfigError::KnownViolationBroughtInByNotMember {
                    rule: rule_name(),
                    package: to.clone(),
                    brought_in_by: from.clone(),
                },
            });
        }
        if !to_ok {
            errors.push(ConfigError::KnownViolationToNotTarget {
                rule: rule_name(),
                from: from.clone(),
                to: to.clone(),
            });
        }
        if reason.is_some_and(|reason| reason.trim().is_empty()) {
            errors.push(ConfigError::EmptyKnownViolationReason {
                rule: rule_name(),
                from: from.clone(),
                to: to.clone(),
            });
        }
        let entry = Entry::new(from, to, EntryLocation::KnownViolations);
        match self
            .find_key(&entry.key)
            .map(|index| self.0[index].location)
        {
            Some(EntryLocation::Allow) => {
                errors.push(ConfigError::KnownViolationAlsoAllowed {
                    rule: rule_name(),
                    from: entry.from.clone(),
                    to: entry.to.clone(),
                });
            }
            Some(EntryLocation::KnownViolations) => {
                errors.push(ConfigError::DuplicateKnownViolation {
                    rule: rule_name(),
                    from: entry.from.clone(),
                    to: entry.to.clone(),
                });
            }
            None => {}
        }
        self.0.push(entry);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Finds the index of the first entry with `key`, if there is one.
    fn find_key(&self, key: &(String, String)) -> Option<usize> {
        self.0.iter().position(|entry| entry.key == *key)
    }

    /// Finds the index of the entry for `source` depending on `target`, if there is one.
    pub(crate) fn find(&self, source: &Package, target: &Package) -> Option<usize> {
        self.find_key(&(normalise(source.name()), normalise(target.name())))
    }

    /// Returns the entry at `index` in [`iter`](Self::iter)'s order.
    ///
    /// # Panics
    ///
    /// If there's no entry at `index`.
    pub(crate) fn get(&self, index: usize) -> &Entry {
        &self.0[index]
    }

    /// The entries, in order: `allow` entries, then known violations.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.0.iter()
    }
}

impl Entry {
    fn new(from: String, to: String, location: EntryLocation) -> Self {
        let key = (normalise(&from), normalise(&to));
        Self {
            from,
            to,
            location,
            key,
        }
    }
}
