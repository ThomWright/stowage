//! Rules as written in `stowage.toml`, and deserialising them.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::{PathKind, Reach};
use crate::de::{self, Expected};
use crate::group::GroupDef;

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
    #[serde(deserialize_with = "selector")]
    pub(super) from: GroupDef,
    #[serde(deserialize_with = "selector")]
    pub(super) to: GroupDef,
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

fn all_kinds() -> BTreeSet<PathKind> {
    BTreeSet::from([PathKind::Normal, PathKind::Build, PathKind::Dev])
}

/// Deserialises a rule's `from` or `to`: a crate name or a list of them (shorthand for a group
/// with just `name`), or a table with a group's keys.
fn selector<'de, D: Deserializer<'de>>(deserializer: D) -> Result<GroupDef, D::Error> {
    deserializer.deserialize_any(SelectorVisitor)
}

struct SelectorVisitor;

impl SelectorVisitor {
    fn crates(names: Vec<String>) -> GroupDef {
        GroupDef {
            name: Some(names),
            ..GroupDef::default()
        }
    }
}

impl<'de> Visitor<'de> for SelectorVisitor {
    type Value = GroupDef;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a crate name, a list of them, or a table")
    }

    fn visit_str<E: Error>(self, name: &str) -> Result<GroupDef, E> {
        Ok(Self::crates(vec![name.to_owned()]))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<GroupDef, A::Error> {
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

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<GroupDef, A::Error> {
        GroupDef::deserialize(MapAccessDeserializer::new(map))
    }
}

impl RuleDef {
    pub(crate) fn from(&self) -> &GroupDef {
        &self.from
    }

    pub(crate) fn to(&self) -> &GroupDef {
        &self.to
    }
}
