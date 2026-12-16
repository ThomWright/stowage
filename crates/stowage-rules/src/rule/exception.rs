//! Exceptions to a rule: a source package may depend on a target package, despite the rule.

use super::Rule;
use super::def::{AllowDef, KnownViolationDef};
use crate::diagnostic::ConfigError;
use crate::graph::Package;
use crate::group::normalise;

/// The file of known violations, next to `stowage.toml`.
pub(crate) const KNOWN_VIOLATIONS_FILE: &str = "stowage-violations.toml";

/// A rule's exceptions: its `allow` entries in the order they're written, then its known
/// violations in the order they're written.
#[derive(Debug, Default)]
pub(crate) struct Exceptions(Vec<Exception>);

/// An exception to a rule: its source package `from` may depend on its target package `to`, through
/// any path. Covers every version of either package.
#[derive(Debug)]
pub(crate) struct Exception {
    /// The source package's name as written.
    pub(crate) from: String,
    /// The target package's name as written.
    pub(crate) to: String,
    pub(crate) location: ExceptionLocation,
    /// The source and target names, normalised as in groups.
    key: (String, String),
}

/// Where an exception is written, which says whether it's intended or debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExceptionLocation {
    /// In the rule's `allow`, in `stowage.toml`: an intended part of the design.
    Allow,
    /// In `stowage-violations.toml`: debt, such as violations from before the rule was adopted.
    KnownViolations,
}

/// Returns whether an exception's packages make sense for a rule: (whether `from` names one of the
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
        named(to).any(|package| rule.to.matches(package)),
    )
}

impl Exceptions {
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
        let mut exceptions = Self::default();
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
            let exception = Exception::new(from, to, ExceptionLocation::Allow);
            if exceptions.find_key(&exception.key).is_some() {
                errors.push(ConfigError::DuplicateAllow {
                    rule: rule_name(),
                    from: exception.from.clone(),
                    to: exception.to.clone(),
                });
            }
            exceptions.0.push(exception);
        }
        if errors.is_empty() {
            Ok(exceptions)
        } else {
            Err(errors)
        }
    }

    /// Validates a known violation of `rule` against its sources, targets and other exceptions,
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
            errors.push(ConfigError::KnownViolationFromNotSource {
                rule: rule_name(),
                from: from.clone(),
                to: to.clone(),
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
        let exception = Exception::new(from, to, ExceptionLocation::KnownViolations);
        match self
            .find_key(&exception.key)
            .map(|index| self.0[index].location)
        {
            Some(ExceptionLocation::Allow) => {
                errors.push(ConfigError::KnownViolationAlsoAllowed {
                    rule: rule_name(),
                    from: exception.from.clone(),
                    to: exception.to.clone(),
                });
            }
            Some(ExceptionLocation::KnownViolations) => {
                errors.push(ConfigError::DuplicateKnownViolation {
                    rule: rule_name(),
                    from: exception.from.clone(),
                    to: exception.to.clone(),
                });
            }
            None => {}
        }
        self.0.push(exception);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Finds the index of the first exception with `key`, if there is one.
    fn find_key(&self, key: &(String, String)) -> Option<usize> {
        self.0.iter().position(|exception| exception.key == *key)
    }

    /// Finds the index of the exception for `source` depending on `target`, if there is one.
    pub(crate) fn find(&self, source: &Package, target: &Package) -> Option<usize> {
        self.find_key(&(normalise(source.name()), normalise(target.name())))
    }

    /// Returns the exception at `index` in [`iter`](Self::iter)'s order.
    ///
    /// # Panics
    ///
    /// If there's no exception at `index`.
    pub(crate) fn get(&self, index: usize) -> &Exception {
        &self.0[index]
    }

    /// The exceptions, in order: `allow` entries, then known violations.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Exception> {
        self.0.iter()
    }
}

impl Exception {
    fn new(from: String, to: String, location: ExceptionLocation) -> Self {
        let key = (normalise(&from), normalise(&to));
        Self {
            from,
            to,
            location,
            key,
        }
    }
}
