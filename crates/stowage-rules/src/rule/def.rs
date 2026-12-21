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
#[serde(try_from = "KnownViolationFields")]
pub(crate) struct KnownViolationDef {
    pub(crate) rule: String,
    /// The source, or the workspace member bringing the package in.
    pub(crate) from: String,
    /// The target, or the package brought in.
    pub(crate) to: String,
    /// The keys `from` and `to` are written with.
    pub(super) keys: EntryKeys,
    pub(crate) reason: Option<String>,
}

/// The keys naming a known violation's packages, which depend on the shape of its rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryKeys {
    /// `from` and `to`, for a dependency rule.
    FromAndTo,
    /// `brought-in-by` and `package`, for a package rule.
    PackageAndBroughtInBy,
}

/// The keys of a `[[violation]]` table, before checking which of them go together.
#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    rename_all = "kebab-case",
    expecting = "a table with `rule`, `from` and `to` or `package` and `brought-in-by`, and an \
                 optional `reason`"
)]
struct KnownViolationFields {
    rule: String,
    from: Option<String>,
    to: Option<String>,
    package: Option<String>,
    brought_in_by: Option<String>,
    reason: Option<String>,
}

impl TryFrom<KnownViolationFields> for KnownViolationDef {
    type Error = &'static str;

    fn try_from(fields: KnownViolationFields) -> Result<Self, Self::Error> {
        let KnownViolationFields {
            rule,
            from,
            to,
            package,
            brought_in_by,
            reason,
        } = fields;
        let (from, to, keys) = match (from, to, package, brought_in_by) {
            (Some(from), Some(to), None, None) => (from, to, EntryKeys::FromAndTo),
            (None, None, Some(package), Some(brought_in_by)) => {
                (brought_in_by, package, EntryKeys::PackageAndBroughtInBy)
            }
            (Some(_), None, None, None) => return Err("missing field `to`"),
            (None, Some(_), None, None) => return Err("missing field `from`"),
            (None, None, Some(_), None) => {
                return Err(
                    "missing field `brought-in-by`: the workspace member bringing the package in",
                );
            }
            (None, None, None, Some(_)) => return Err("missing field `package`"),
            (None, None, None, None) => {
                return Err("missing fields `from` and `to`, or `package` and `brought-in-by`");
            }
            _ => {
                return Err(
                    "a known violation has `from` and `to`, or `package` and `brought-in-by`, not \
                     both",
                );
            }
        };
        Ok(Self {
            rule,
            from,
            to,
            keys,
            reason,
        })
    }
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
