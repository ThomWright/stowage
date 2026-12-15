//! Rules as written in `stowage.toml`, and deserialising them.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::{PathKind, Reach};
use crate::de::{self, Expected};
use crate::group::{self, GroupDef};

/// A rule as written in a `[[forbid]]` table.
///
/// Deserialising checks only the shape of the rule. [`Rule::new`](super::Rule::new) checks
/// that it makes sense.
#[derive(Debug, Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table with `name`, `from`, `to` and `reason`"
)]
pub(crate) struct RuleDef {
    pub(super) name: String,
    pub(super) from: SelectorDef,
    pub(super) to: SelectorDef,
    #[serde(default)]
    pub(super) reach: Reach,
    #[serde(default = "all_kinds")]
    pub(super) kinds: BTreeSet<PathKind>,
    pub(super) reason: String,
    #[serde(default)]
    pub(super) allow: Vec<AllowDef>,
}

/// An `allow` entry as written. Deserialising checks only its shape.
/// [`Exceptions::new`](super::exception::Exceptions::new) checks that it makes sense.
#[derive(Debug, Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table with `from`, `to` and `reason`"
)]
pub(crate) struct AllowDef {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) reason: String,
}

/// A known violation as written, in the known violations file. Deserialising checks only its
/// shape. [`Rule::add_known_violation`](super::Rule::add_known_violation) checks that it makes
/// sense.
#[derive(Debug, Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table with `rule`, `from`, `to` and an optional `reason`"
)]
pub(crate) struct KnownViolationDef {
    pub(crate) rule: String,
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) reason: Option<String>,
}

/// A rule's `from` or `to` as written: a crate name or a list of them (shorthand for an inline
/// group with just `name`), `{ group = ... }`, or an inline group.
#[derive(Debug)]
pub(crate) enum SelectorDef {
    /// `{ group = "x" }` or `{ group = ["x", "y"] }`.
    Groups(Vec<String>),
    Inline(GroupDef),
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
