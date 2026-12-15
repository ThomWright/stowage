//! Groups: selectors over the packages in a graph, either named in `[groups]` or written inline
//! in a rule.

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer};
use wildmatch::WildMatch;

use crate::de::{self, Expected};
use crate::diagnostic::{ConfigError, GroupId};
use crate::graph::Package;

/// A group as written, such as `{ name = "*-tests", workspace = true }`: a definition in the
/// config's `[groups]` table, or an inline group in a rule.
///
/// Deserialising checks only the shape of the definition. [`Group::new`] checks that it makes
/// sense.
#[derive(Debug, Default, Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "a table of conditions, such as `{ name = \"*-tests\" }`"
)]
pub(crate) struct GroupDef {
    #[serde(default, deserialize_with = "names")]
    pub(crate) name: Option<Vec<String>>,
    pub(crate) workspace: Option<bool>,
    pub(crate) bin: Option<bool>,
    #[serde(default, deserialize_with = "except")]
    pub(crate) except: Option<Vec<String>>,
}

pub(crate) fn names<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    de::strings(
        deserializer,
        Expected {
            item: "a glob string",
            value: "a glob string or a list of them",
            table: "table matchers like `{ regex = \"...\" }` aren't supported; use a glob string",
        },
    )
    .map(Some)
}

pub(crate) fn except<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    de::strings(
        deserializer,
        Expected {
            item: "a glob string",
            value: "a glob string or a list of them",
            table: "`except` takes a glob string or a list of them; leaving out a named group isn't supported",
        },
    )
    .map(Some)
}

/// A selector over packages. A package is in the group if it meets all of the group's
/// conditions, and its name matches none of the `except` patterns.
#[derive(Debug)]
pub(crate) struct Group {
    /// The package's name matches at least one of these.
    names: Option<Vec<NamePattern>>,
    /// The package is, or isn't, a workspace member.
    workspace: Option<bool>,
    /// The package has, or doesn't have, a bin target.
    bin: Option<bool>,
    /// The package's name matches none of these.
    except: Vec<NamePattern>,
}

/// A glob over crate names: `*` matches any run of characters, and `?` matches exactly one.
///
/// Names are compared the way crates.io decides whether two names are the same crate: ignoring
/// case, and treating `-` and `_` as the same. So `serde_json` matches `serde-json`, and
/// `*-tests` matches `orders_tests`.
#[derive(Debug)]
struct NamePattern {
    /// The pattern as written.
    pattern: String,
    glob: WildMatch,
}

/// The groups defined in a config's `[groups]` table.
///
/// Each is shared, so a rule can hold the groups it refers to.
#[derive(Debug)]
pub(crate) struct Groups(BTreeMap<String, Arc<Group>>);

impl Groups {
    /// Validates the definitions from a `[groups]` table, keyed by group name.
    ///
    /// Returns the valid groups, plus an error for each problem in the others, ordered by group
    /// name.
    pub(crate) fn new(defs: BTreeMap<String, GroupDef>) -> (Self, Vec<ConfigError>) {
        let mut groups = BTreeMap::new();
        let mut errors = Vec::new();
        for (name, def) in defs {
            if !is_valid_name(&name) {
                errors.push(ConfigError::InvalidGroupName { group: name });
                continue;
            }
            match Group::new(&GroupId::Named(name.clone()), def) {
                Ok(group) => {
                    groups.insert(name, Arc::new(group));
                }
                Err(mut group_errors) => errors.append(&mut group_errors),
            }
        }
        (Self(groups), errors)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Arc<Group>> {
        self.0.get(name)
    }

    /// Every group, ordered by name.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Group)> {
        self.0.iter().map(|(name, group)| (name.as_str(), &**group))
    }
}

impl Group {
    /// Validates a group, reporting problems against `id`.
    ///
    /// # Errors
    ///
    /// Returns every problem found.
    pub(crate) fn new(id: &GroupId, def: GroupDef) -> Result<Self, Vec<ConfigError>> {
        let GroupDef {
            name: names,
            workspace,
            bin,
            except,
        } = def;
        if names.is_none() && workspace.is_none() && bin.is_none() {
            return Err(vec![ConfigError::GroupHasNoConditions {
                group: id.clone(),
            }]);
        }
        let mut errors = Vec::new();
        let names = match names {
            Some(patterns) if patterns.is_empty() => {
                errors.push(ConfigError::EmptyNameList { group: id.clone() });
                None
            }
            Some(patterns) => Some(NamePattern::parse_all(id, &patterns, &mut errors)),
            None => None,
        };
        let except = match except {
            Some(patterns) if patterns.is_empty() => {
                errors.push(ConfigError::EmptyExceptList { group: id.clone() });
                Vec::new()
            }
            Some(patterns) => NamePattern::parse_all(id, &patterns, &mut errors),
            None => Vec::new(),
        };
        if errors.is_empty() {
            Ok(Self {
                names,
                workspace,
                bin,
                except,
            })
        } else {
            Err(errors)
        }
    }

    /// Whether `package` is in the group.
    pub(crate) fn matches(&self, package: &Package) -> bool {
        self.meets_conditions(package)
            && !self.except.iter().any(|pattern| pattern.matches(package))
    }

    /// Whether `package` meets all of the group's conditions, ignoring `except`.
    fn meets_conditions(&self, package: &Package) -> bool {
        self.names
            .as_ref()
            .is_none_or(|names| names.iter().any(|pattern| pattern.matches(package)))
            && self.meets_flags(package)
    }

    /// Whether `package` meets the group's `workspace` and `bin` conditions.
    fn meets_flags(&self, package: &Package) -> bool {
        self.workspace
            .is_none_or(|workspace| workspace == package.workspace_member)
            && self.bin.is_none_or(|bin| bin == package.has_bin)
    }

    /// Errors for a group which selects workspace members but matches none, or has a pattern with
    /// no effect on which members it matches, as described on
    /// [`ConfigError::GroupMatchesNoMembers`], [`ConfigError::PatternMatchesNoMembers`] and
    /// [`ConfigError::ExceptMatchesNoMembers`].
    ///
    /// `used_as_source` says whether a rule uses the group in `from`, which makes it select
    /// members whatever its conditions.
    pub(crate) fn member_errors(
        &self,
        id: &GroupId,
        used_as_source: bool,
        members: &[&Package],
    ) -> Vec<ConfigError> {
        if !(used_as_source || self.workspace == Some(true)) {
            return Vec::new();
        }
        if !members.iter().any(|member| self.matches(member)) {
            return vec![ConfigError::GroupMatchesNoMembers { group: id.clone() }];
        }
        let unmatched_names = self.names.iter().flatten().filter(|pattern| {
            !members
                .iter()
                .any(|member| pattern.matches(member) && self.meets_flags(member))
        });
        let unmatched_except = self.except.iter().filter(|pattern| {
            !members
                .iter()
                .any(|member| pattern.matches(member) && self.meets_conditions(member))
        });
        unmatched_names
            .map(|pattern| ConfigError::PatternMatchesNoMembers {
                group: id.clone(),
                pattern: pattern.pattern.clone(),
            })
            .chain(
                unmatched_except.map(|pattern| ConfigError::ExceptMatchesNoMembers {
                    group: id.clone(),
                    pattern: pattern.pattern.clone(),
                }),
            )
            .collect()
    }
}

/// Whether `name` is allowed as the name of a group or rule: letters, digits, `-` and `_`.
pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

impl NamePattern {
    /// Parses each of `patterns`, adding an error to `errors` for each that's invalid.
    fn parse_all(id: &GroupId, patterns: &[String], errors: &mut Vec<ConfigError>) -> Vec<Self> {
        patterns
            .iter()
            .filter_map(|pattern| {
                Self::parse(id, pattern)
                    .map_err(|error| errors.push(error))
                    .ok()
            })
            .collect()
    }

    /// Parses a name pattern, rejecting an empty pattern, a `!` prefix, and characters which
    /// can't appear in a crate name.
    ///
    /// Rejecting those characters means syntax such as `[abc]` or `{a,b}` fails loudly instead of
    /// silently matching nothing, and adding that syntax later can't change what an existing
    /// pattern matches.
    fn parse(id: &GroupId, pattern: &str) -> Result<Self, ConfigError> {
        let group = || id.clone();
        if pattern.is_empty() {
            return Err(ConfigError::EmptyPattern { group: group() });
        }
        // Crate names can't contain `!`, so this is someone negating the way other tools do, and
        // deserves a pointer to `except`.
        if pattern.starts_with('!') {
            return Err(ConfigError::PrefixNegation {
                group: group(),
                pattern: pattern.to_owned(),
            });
        }
        if let Some(character) = pattern
            .chars()
            .find(|&c| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '*' | '?')))
        {
            return Err(ConfigError::InvalidPattern {
                group: group(),
                pattern: pattern.to_owned(),
                character,
            });
        }
        Ok(Self {
            pattern: pattern.to_owned(),
            glob: WildMatch::new(&normalise(pattern)),
        })
    }

    fn matches(&self, package: &Package) -> bool {
        self.glob.matches(&normalise(&package.name))
    }
}

/// The form of a crate name used for comparison, as described on [`NamePattern`].
pub(crate) fn normalise(name: &str) -> String {
    name.to_lowercase().replace('_', "-")
}
