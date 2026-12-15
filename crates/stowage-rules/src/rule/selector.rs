//! The crates selected by a rule's `from` or `to`.

use std::sync::Arc;

use super::SelectorDef;
use crate::diagnostic::{ConfigError, GroupId};
use crate::graph::Package;
use crate::group::{Group, Groups};

/// The crates selected by a rule's `from` or `to`.
#[derive(Debug)]
pub(crate) enum Selector {
    /// The crates in any of these named groups. Each is kept separate, so the group containing a
    /// target can be named.
    Groups(Vec<NamedGroup>),
    Inline(Group),
}

/// A named group referred to by a rule.
#[derive(Debug)]
pub(crate) struct NamedGroup {
    pub(crate) name: String,
    group: Arc<Group>,
}

impl Selector {
    /// Validates the rule's `key`, adding each problem to `errors`. Returns `None` if it's
    /// invalid, or refers to a named group which isn't in `groups`.
    ///
    /// `is_defined` says whether a group name was defined, even if its definition was invalid,
    /// so that an invalid group doesn't also cause an unknown-group error. `groups` holds the
    /// valid named groups.
    pub(super) fn new(
        def: SelectorDef,
        rule: &str,
        key: &'static str,
        is_defined: impl Fn(&str) -> bool,
        groups: &Groups,
        members: &[&Package],
        errors: &mut Vec<ConfigError>,
    ) -> Option<Self> {
        match def {
            SelectorDef::Groups(names) => {
                if names.is_empty() {
                    errors.push(ConfigError::EmptyGroupList {
                        rule: rule.to_owned(),
                        key,
                    });
                }
                let mut referred = Vec::new();
                let mut resolved = true;
                for name in names {
                    let Some(group) = groups.get(&name) else {
                        resolved = false;
                        if !is_defined(&name) {
                            errors.push(ConfigError::UnknownGroup {
                                rule: rule.to_owned(),
                                group: name,
                            });
                        }
                        continue;
                    };
                    referred.push(NamedGroup {
                        name,
                        group: Arc::clone(group),
                    });
                }
                resolved.then_some(Self::Groups(referred))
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

    /// Whether `package` is one of the crates selected.
    pub(crate) fn selects(&self, package: &Package) -> bool {
        match self {
            Self::Groups(named) => named.iter().any(|named| named.group.matches(package)),
            Self::Inline(group) => group.matches(package),
        }
    }

    /// The first of the named groups containing `package`, if the selector refers to named
    /// groups.
    pub(crate) fn target_group(&self, package: &Package) -> Option<&str> {
        match self {
            Self::Groups(named) => named
                .iter()
                .find(|named| named.group.matches(package))
                .map(|named| named.name.as_str()),
            Self::Inline(_) => None,
        }
    }
}
