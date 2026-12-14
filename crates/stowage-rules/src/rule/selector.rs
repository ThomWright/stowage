//! The crates selected by a rule's `from` or `to`.

use super::SelectorDef;
use crate::diagnostic::{ConfigError, GroupId};
use crate::graph::Package;
use crate::group::{Group, Groups};

/// The crates selected by a rule's `from` or `to`.
#[derive(Debug)]
pub(crate) enum Selector {
    /// The crates in any of these named groups. Each is kept separate, so the group containing a
    /// target can be named.
    Groups(Vec<String>),
    Inline(Group),
}

impl Selector {
    /// Validates the rule's `key`, adding each problem to `errors`. Returns `None` if it's
    /// invalid.
    pub(super) fn new(
        def: SelectorDef,
        rule: &str,
        key: &'static str,
        is_defined: impl Fn(&str) -> bool,
        members: &[&Package],
        errors: &mut Vec<ConfigError>,
    ) -> Option<Self> {
        match def {
            SelectorDef::Groups(groups) => {
                if groups.is_empty() {
                    errors.push(ConfigError::EmptyGroupList {
                        rule: rule.to_owned(),
                        key,
                    });
                }
                for group in &groups {
                    if !is_defined(group) {
                        errors.push(ConfigError::UnknownGroup {
                            rule: rule.to_owned(),
                            group: group.clone(),
                        });
                    }
                }
                Some(Self::Groups(groups))
            }
            SelectorDef::Inline(def) => {
                let id = GroupId::Inline {
                    rule: rule.to_owned(),
                    key,
                };
                match Group::new(&id, def) {
                    Ok(group) => {
                        errors.extend(group.member_errors(&id, key == "from", members));
                        Some(Self::Inline(group))
                    }
                    Err(mut group_errors) => {
                        errors.append(&mut group_errors);
                        None
                    }
                }
            }
        }
    }

    /// Whether every named group referred to is valid, so the crates selected are known.
    pub(crate) fn is_known(&self, groups: &Groups) -> bool {
        match self {
            Self::Groups(names) => names.iter().all(|name| groups.get(name).is_some()),
            Self::Inline(_) => true,
        }
    }

    /// Whether `package` is one of the crates selected.
    pub(crate) fn selects(&self, groups: &Groups, package: &Package) -> bool {
        match self {
            Self::Groups(names) => names
                .iter()
                .any(|name| groups.get(name).is_some_and(|group| group.matches(package))),
            Self::Inline(group) => group.matches(package),
        }
    }

    /// The first of the named groups containing `package`, if the selector refers to named
    /// groups.
    pub(crate) fn target_group(&self, groups: &Groups, package: &Package) -> Option<&str> {
        match self {
            Self::Groups(names) => names
                .iter()
                .find(|name| groups.get(name).is_some_and(|group| group.matches(package)))
                .map(String::as_str),
            Self::Inline(_) => None,
        }
    }
}
