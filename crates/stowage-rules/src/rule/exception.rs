//! Exceptions to a rule: a source crate may depend on a target crate, despite the rule.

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

/// Whether an exception's crates make sense for a rule: (whether `from` names one of the rule's
/// sources, whether `to` names one of its targets), among `packages`.
fn names_make_sense(
    rule: &Rule,
    groups: &Groups,
    packages: &[Package],
    from: &str,
    to: &str,
) -> (bool, bool) {
    let named = |name: &str| {
        let name = normalise(name);
        packages
            .iter()
            .filter(move |package| normalise(&package.name) == name)
    };
    (
        named(from).any(|package| rule.is_source(groups, package)),
        named(to).any(|package| rule.to.selects(groups, package)),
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
        groups: &Groups,
        packages: &[Package],
    ) -> Result<Self, Vec<ConfigError>> {
        let mut errors = Vec::new();
        let mut exceptions = Self::default();
        for AllowDef { from, to, reason } in defs {
            let rule_name = || rule.name.clone();
            let (from_ok, to_ok) = names_make_sense(rule, groups, packages, &from, &to);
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
            let exception = Exception::new(from, to);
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

    /// The index of the exception for `source` depending on `target`, if there is one.
    pub(crate) fn find(&self, source: &Package, target: &Package) -> Option<usize> {
        self.find_key(&(normalise(&source.name), normalise(&target.name)))
    }

    /// The index of the first exception with `key`, if there is one.
    fn find_key(&self, key: &(String, String)) -> Option<usize> {
        self.0.iter().position(|exception| exception.key == *key)
    }

    /// The exceptions, in the order they're written.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Exception> {
        self.0.iter()
    }
}

impl Exception {
    fn new(from: String, to: String) -> Self {
        let key = (normalise(&from), normalise(&to));
        Self { from, to, key }
    }
}
