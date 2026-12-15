//! Rules as written in `stowage.toml`, and deserialising them.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::{PathKind, Reach};
use crate::group::{GroupDef, selector};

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

impl RuleDef {
    pub(crate) fn from(&self) -> &GroupDef {
        &self.from
    }

    pub(crate) fn to(&self) -> &GroupDef {
        &self.to
    }
}
