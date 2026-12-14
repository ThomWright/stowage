//! Exceptions to a rule: a source crate may depend on a target crate, despite the rule.

use std::collections::BTreeSet;

use super::Rule;
use super::def::AllowDef;
use crate::diagnostic::ConfigError;
use crate::graph::Package;
use crate::group::{Groups, normalise};

/// A rule's exceptions, in the order they're written.
#[derive(Debug, Default)]
pub(crate) struct Exceptions(Vec<Exception>);

/// An exception to a rule: its source crate `from` may depend on its target crate `to`, through
/// any path. Covers every version of either crate.
#[derive(Debug)]
pub(crate) struct Exception {
    /// The source crate's name as written.
    pub(crate) from: String,
    /// The target crate's name as written.
    pub(crate) to: String,
    /// The source and target names, normalised as in groups.
    key: (String, String),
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
        groups: &Groups,
        packages: &[Package],
    ) -> Result<Self, Vec<ConfigError>> {
        let named = |name: &str| {
            let name = normalise(name);
            packages
                .iter()
                .filter(move |package| normalise(&package.name) == name)
        };
        let mut errors = Vec::new();
        let mut exceptions = Vec::new();
        let mut seen = BTreeSet::new();
        for AllowDef { from, to, reason } in defs {
            let rule_name = || rule.name.clone();
            if !named(&from).any(|package| rule.is_source(groups, package)) {
                errors.push(ConfigError::AllowFromNotSource {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            if !named(&to).any(|package| rule.to.selects(groups, package)) {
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
            let key = (normalise(&from), normalise(&to));
            if !seen.insert(key.clone()) {
                errors.push(ConfigError::DuplicateAllow {
                    rule: rule_name(),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            exceptions.push(Exception { from, to, key });
        }
        if errors.is_empty() {
            Ok(Self(exceptions))
        } else {
            Err(errors)
        }
    }

    /// The index of the exception for `source` depending on `target`, if there is one.
    pub(crate) fn find(&self, source: &Package, target: &Package) -> Option<usize> {
        let key = (normalise(&source.name), normalise(&target.name));
        self.0.iter().position(|exception| exception.key == key)
    }

    /// The exceptions, in the order they're written.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Exception> {
        self.0.iter()
    }
}
