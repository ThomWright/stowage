//! Rules as written in `stowage.toml`, and deserialising them.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::{PathKind, Reach};
use crate::group::{GroupDef, optional_selector};

/// A rule as written in a `[[forbid]]` table.
///
/// Deserialising checks only the shape of the rule. [`Rule::new`](super::Rule::new) checks
/// that it makes sense.
#[derive(Debug, Deserialize)]
#[serde(try_from = "RuleFields")]
pub(crate) struct RuleDef {
    pub(super) name: String,
    pub(super) shape: ShapeDef,
    pub(super) kinds: BTreeSet<PathKind>,
    pub(super) reason: String,
    pub(super) allow: Vec<AllowDef>,
}

/// What a rule forbids, as written.
#[derive(Debug)]
pub(crate) enum ShapeDef {
    /// Dependencies of a package in `from` on a package in `to`.
    Dependencies {
        from: GroupDef,
        to: GroupDef,
        reach: Reach,
    },
    /// The packages in `packages`.
    Packages(GroupDef),
}

/// The keys of a `[[forbid]]` table, before checking which of them go together.
#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table with `name`, `packages` or `from` and `to`, and `reason`"
)]
struct RuleFields {
    name: String,
    #[serde(default, deserialize_with = "optional_selector")]
    packages: Option<GroupDef>,
    #[serde(default, deserialize_with = "optional_selector")]
    from: Option<GroupDef>,
    #[serde(default, deserialize_with = "optional_selector")]
    to: Option<GroupDef>,
    transitive: Option<bool>,
    #[serde(default = "all_kinds")]
    kinds: BTreeSet<PathKind>,
    reason: String,
    allow: Option<Vec<AllowDef>>,
}

impl TryFrom<RuleFields> for RuleDef {
    type Error = &'static str;

    fn try_from(fields: RuleFields) -> Result<Self, Self::Error> {
        let RuleFields {
            name,
            packages,
            from,
            to,
            transitive,
            kinds,
            reason,
            allow,
        } = fields;
        let shape = if let Some(packages) = packages {
            if from.is_some() || to.is_some() || transitive.is_some() {
                return Err(
                    "a rule with `packages` can't have `from`, `to` or `transitive`: it forbids \
                     packages, not dependencies",
                );
            }
            if allow.is_some() {
                return Err("a rule with `packages` can't have `allow` entries");
            }
            ShapeDef::Packages(packages)
        } else {
            match (from, to) {
                (Some(from), Some(to)) => ShapeDef::Dependencies {
                    from,
                    to,
                    reach: if transitive.unwrap_or(false) {
                        Reach::Transitive
                    } else {
                        Reach::Direct
                    },
                },
                (Some(_), None) => return Err("missing field `to`"),
                (None, Some(_)) => return Err("missing field `from`"),
                (None, None) => return Err("missing field `packages`, or `from` and `to`"),
            }
        };
        Ok(Self {
            name,
            shape,
            kinds,
            reason,
            allow: allow.unwrap_or_default(),
        })
    }
}

/// An `allow` entry as written. Deserialising checks only its shape.
/// [`Entries::new`](super::entry::Entries::new) checks that it makes sense.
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
    /// Returns the groups written in the rule's `packages`, or its `from` and `to`.
    pub(crate) fn selectors(&self) -> Vec<&GroupDef> {
        match &self.shape {
            ShapeDef::Dependencies { from, to, .. } => vec![from, to],
            ShapeDef::Packages(packages) => vec![packages],
        }
    }
}
