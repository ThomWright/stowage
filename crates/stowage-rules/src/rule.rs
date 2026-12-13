//! Forbid rules: which crates may not depend on which.

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fmt;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::config::{ConfigError, GroupId};
use crate::de::{self, Expected};
use crate::graph::Package;
use crate::group::{self, Group, GroupDef, Groups, is_valid_name};

/// A rule as written in a `[[forbid]]` table.
///
/// Deserialising checks only the shape of the rule. [`Rule::new`] checks that it makes sense.
#[derive(Debug, Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table with `name`, `from`, `to` and `reason`"
)]
pub(crate) struct RuleDef {
    name: String,
    from: SelectorDef,
    to: SelectorDef,
    #[serde(default)]
    reach: Reach,
    #[serde(default = "all_kinds")]
    kinds: BTreeSet<PathKind>,
    reason: String,
}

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

/// A rule's `from` or `to` as written: a crate name or a list of them (shorthand for an inline
/// group with just `name`), `{ group = ... }`, or an inline group.
#[derive(Debug)]
pub(crate) enum SelectorDef {
    /// `{ group = "x" }` or `{ group = ["x", "y"] }`.
    Groups(Vec<String>),
    Inline(GroupDef),
}

/// The crates selected by a rule's `from` or `to`.
#[derive(Debug)]
pub(crate) enum Selector {
    /// The crates in any of these named groups. Each is kept separate, so the group containing a
    /// target can be named.
    Groups(Vec<String>),
    Inline(Group),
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

fn all_kinds() -> BTreeSet<PathKind> {
    BTreeSet::from([PathKind::Normal, PathKind::Build, PathKind::Dev])
}

/// A table in a rule's `from` or `to`: either `group` alone, or an inline group's keys.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableDef {
    #[serde(default, deserialize_with = "group_names")]
    group: Option<Vec<String>>,
    #[serde(default, deserialize_with = "group::names")]
    name: Option<Vec<String>>,
    workspace: Option<bool>,
    bin: Option<bool>,
    #[serde(default, deserialize_with = "group::except")]
    except: Option<Vec<String>>,
}

fn group_names<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    de::strings(
        deserializer,
        Expected {
            item: "a group name",
            value: "a group name or a list of them",
            table: "`group` takes a group name or a list of them",
        },
    )
    .map(Some)
}

impl<'de> Deserialize<'de> for SelectorDef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SelectorVisitor)
    }
}

struct SelectorVisitor;

impl SelectorVisitor {
    fn crates(names: Vec<String>) -> SelectorDef {
        SelectorDef::Inline(GroupDef {
            name: Some(names),
            ..GroupDef::default()
        })
    }
}

impl<'de> Visitor<'de> for SelectorVisitor {
    type Value = SelectorDef;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a crate name, a list of them, or a table")
    }

    fn visit_str<E: Error>(self, name: &str) -> Result<SelectorDef, E> {
        Ok(Self::crates(vec![name.to_owned()]))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<SelectorDef, A::Error> {
        let names = de::strings(
            SeqAccessDeserializer::new(seq),
            Expected {
                item: "a crate name",
                value: "a crate name or a list of them",
                table: "a list here takes crate names only; to refer to several named groups, write `{ group = [...] }`",
            },
        )?;
        Ok(Self::crates(names))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<SelectorDef, A::Error> {
        let TableDef {
            group,
            name,
            workspace,
            bin,
            except,
        } = TableDef::deserialize(MapAccessDeserializer::new(map))?;
        match group {
            Some(_)
                if name.is_some() || workspace.is_some() || bin.is_some() || except.is_some() =>
            {
                Err(Error::custom(
                    "a table with `group` refers to named groups, so it can't also have `name`, `workspace`, `bin` or `except`",
                ))
            }
            Some(groups) => Ok(SelectorDef::Groups(groups)),
            None => Ok(SelectorDef::Inline(GroupDef {
                name,
                workspace,
                bin,
                except,
            })),
        }
    }
}

impl RuleDef {
    pub(crate) fn from(&self) -> &SelectorDef {
        &self.from
    }

    pub(crate) fn to(&self) -> &SelectorDef {
        &self.to
    }
}

impl SelectorDef {
    /// The named groups referred to.
    pub(crate) fn groups(&self) -> &[String] {
        match self {
            Self::Groups(groups) => groups,
            Self::Inline(_) => &[],
        }
    }
}

impl Rule {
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

impl Selector {
    /// Validates the rule's `key`, adding each problem to `errors`. Returns `None` if it's
    /// invalid.
    fn new(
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
