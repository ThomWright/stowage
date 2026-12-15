//! Groups: selectors over the packages in a graph, either named in `[groups]` or written inline
//! in a rule.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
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
    #[serde(default, deserialize_with = "group_names")]
    pub(crate) group: Option<Vec<String>>,
    #[serde(default, deserialize_with = "names")]
    pub(crate) name: Option<Vec<String>>,
    pub(crate) workspace: Option<bool>,
    pub(crate) bin: Option<bool>,
    #[serde(default, deserialize_with = "except")]
    pub(crate) except: Option<Vec<String>>,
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

fn names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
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

fn except<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<String>>, D::Error> {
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

/// Deserialises a rule's `from` or `to`: a crate name or a list of them (shorthand for a group
/// with just `name`), or a table with a group's keys.
pub(crate) fn selector<'de, D: Deserializer<'de>>(deserializer: D) -> Result<GroupDef, D::Error> {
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

/// A selector over packages. A package is in the group if it meets all of the group's
/// conditions, and its name matches none of the `except` patterns.
#[derive(Debug)]
pub(crate) struct Group {
    /// The package is in at least one of these named groups.
    groups: Option<Vec<NamedGroup>>,
    /// The package's name matches at least one of these.
    names: Option<Vec<NamePattern>>,
    /// The package is, or isn't, a workspace member.
    workspace: Option<bool>,
    /// The package has, or doesn't have, a bin target.
    bin: Option<bool>,
    /// The package's name matches none of these.
    except: Vec<NamePattern>,
}

/// A named group referred to by another group, or by a rule.
#[derive(Debug)]
struct NamedGroup {
    name: String,
    group: Arc<Group>,
}

/// What a group name refers to.
pub(crate) enum Reference {
    /// A valid group.
    Valid(Arc<Group>),
    /// A group which is defined, but invalid. Its errors are reported with it, so a group or
    /// rule referring to it gets no error of its own for referring to it.
    Invalid,
    /// No group is defined with the name.
    Unknown,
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
#[derive(Debug)]
pub(crate) struct Groups {
    /// The valid groups, by name. Each is shared, so the groups and rules referring to it can
    /// hold it.
    valid: BTreeMap<String, Arc<Group>>,
    /// The name of every group defined, valid or not.
    defined: BTreeSet<String>,
    /// The names of the valid groups, each after the groups it refers to.
    order: Vec<String>,
}

impl Groups {
    /// Validates the definitions from a `[groups]` table, keyed by group name.
    ///
    /// Returns the valid groups, plus an error for each problem in the others. Groups referring to each other in a cycle get one error for the cycle, and no other
    /// errors. Groups referring to an invalid group are invalid, but get no error for it.
    pub(crate) fn new(defs: BTreeMap<String, GroupDef>) -> (Self, Vec<ConfigError>) {
        let mut errors = Vec::new();
        let defined = defs.keys().cloned().collect();
        let mut defs: BTreeMap<String, GroupDef> = defs
            .into_iter()
            .filter(|(name, _)| {
                let valid = is_valid_name(name);
                if !valid {
                    errors.push(ConfigError::InvalidGroupName {
                        group: name.clone(),
                    });
                }
                valid
            })
            .collect();
        for cycle in cycles(&defs) {
            for name in &cycle {
                defs.remove(name);
            }
            errors.push(ConfigError::GroupCycle { groups: cycle });
        }
        let mut groups = Self {
            valid: BTreeMap::new(),
            defined,
            order: Vec::new(),
        };
        while let Some(name) = defs.keys().next().cloned() {
            groups.build(&name, &mut defs, &mut errors);
        }
        (groups, errors)
    }

    /// Validates the group `name`, if it's still in `defs`, after the groups it refers to.
    fn build(
        &mut self,
        name: &str,
        defs: &mut BTreeMap<String, GroupDef>,
        errors: &mut Vec<ConfigError>,
    ) {
        let Some(def) = defs.remove(name) else {
            return;
        };
        for referred in def.group.iter().flatten() {
            self.build(referred, defs, errors);
        }
        let id = GroupId::Named(name.to_owned());
        if let Some(group) = Group::new(&id, def, |name| self.resolve(name), errors) {
            self.valid.insert(name.to_owned(), Arc::new(group));
            self.order.push(name.to_owned());
        }
    }

    /// Checks each group with `workspace = true` against the workspace's `members`, as
    /// described on [`Group::member_errors`].
    ///
    /// A group which fails, or refers to one which did, is no longer valid, so the groups and
    /// rules using it get no extra errors for the same cause.
    pub(crate) fn check_members(&mut self, members: &[&Package]) -> Vec<ConfigError> {
        let mut errors = Vec::new();
        let mut failed = BTreeSet::new();
        for name in &self.order {
            let group = &self.valid[name];
            let fails = if group.refers_to_any(&failed) {
                true
            } else if group.claims_members() {
                let group_errors = group.member_errors(&GroupId::Named(name.clone()), members);
                let fails = !group_errors.is_empty();
                errors.extend(group_errors);
                fails
            } else {
                false
            };
            if fails {
                failed.insert(name.clone());
            }
        }
        self.valid.retain(|name, _| !failed.contains(name));
        self.order.retain(|name| !failed.contains(name));
        errors
    }

    /// What the group name `name` refers to.
    pub(crate) fn resolve(&self, name: &str) -> Reference {
        match self.valid.get(name) {
            Some(group) => Reference::Valid(Arc::clone(group)),
            None if self.defined.contains(name) => Reference::Invalid,
            None => Reference::Unknown,
        }
    }

    #[cfg(test)]
    pub(crate) fn get(&self, name: &str) -> Option<&Arc<Group>> {
        self.valid.get(name)
    }

    /// The name of every valid group, in name order.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.valid.keys().map(String::as_str)
    }
}

/// The sets of groups among `defs` which refer to each other in a cycle, including a group
/// referring to itself. Each set is in name order, and the sets are ordered by their first group.
fn cycles(defs: &BTreeMap<String, GroupDef>) -> Vec<Vec<String>> {
    let reached: BTreeMap<&str, BTreeSet<&str>> = defs
        .keys()
        .map(|name| (name.as_str(), reachable(defs, name)))
        .collect();
    let mut cycles = Vec::new();
    let mut in_cycle = BTreeSet::new();
    for (&name, from_name) in &reached {
        if !from_name.contains(name) || in_cycle.contains(name) {
            continue;
        }
        let cycle: Vec<&str> = from_name
            .iter()
            .copied()
            .filter(|&other| reached[other].contains(name))
            .collect();
        in_cycle.extend(cycle.iter().copied());
        cycles.push(cycle.into_iter().map(str::to_owned).collect());
    }
    cycles
}

/// The groups among `defs` reached from the group `start` by following references. `start` is
/// among them only if it's on a cycle.
fn reachable<'a>(defs: &'a BTreeMap<String, GroupDef>, start: &'a str) -> BTreeSet<&'a str> {
    let mut reached = BTreeSet::new();
    let mut to_visit = vec![start];
    while let Some(current) = to_visit.pop() {
        let referred = defs.get(current).and_then(|def| def.group.as_ref());
        for name in referred.into_iter().flatten() {
            if let Some((name, _)) = defs.get_key_value(name)
                && reached.insert(name.as_str())
            {
                to_visit.push(name);
            }
        }
    }
    reached
}

impl Group {
    /// Validates a group, adding each problem to `errors` against `id`. `resolve` finds the
    /// named groups it refers to.
    ///
    /// Returns the group if it's valid, or `None` if it isn't, or refers to an invalid group.
    pub(crate) fn new(
        id: &GroupId,
        def: GroupDef,
        resolve: impl Fn(&str) -> Reference,
        errors: &mut Vec<ConfigError>,
    ) -> Option<Self> {
        let GroupDef {
            group: references,
            name: names,
            workspace,
            bin,
            except,
        } = def;
        if references.is_none() && names.is_none() && workspace.is_none() && bin.is_none() {
            errors.push(ConfigError::GroupHasNoConditions { group: id.clone() });
            return None;
        }
        let errors_before = errors.len();
        let mut resolved = true;
        let groups = match references {
            Some(references) if references.is_empty() => {
                errors.push(ConfigError::EmptyGroupList { group: id.clone() });
                None
            }
            Some(references) => {
                let mut groups = Vec::new();
                for name in references {
                    match resolve(&name) {
                        Reference::Valid(group) => groups.push(NamedGroup { name, group }),
                        Reference::Invalid => resolved = false,
                        Reference::Unknown => errors.push(ConfigError::UnknownGroup {
                            group: id.clone(),
                            name,
                        }),
                    }
                }
                Some(groups)
            }
            None => None,
        };
        let names = match names {
            Some(patterns) if patterns.is_empty() => {
                errors.push(ConfigError::EmptyNameList { group: id.clone() });
                None
            }
            Some(patterns) => Some(NamePattern::parse_all(id, &patterns, errors)),
            None => None,
        };
        let except = match except {
            Some(patterns) if patterns.is_empty() => {
                errors.push(ConfigError::EmptyExceptList { group: id.clone() });
                Vec::new()
            }
            Some(patterns) => NamePattern::parse_all(id, &patterns, errors),
            None => Vec::new(),
        };
        (resolved && errors.len() == errors_before).then_some(Self {
            groups,
            names,
            workspace,
            bin,
            except,
        })
    }

    /// Whether `package` is in the group.
    pub(crate) fn matches(&self, package: &Package) -> bool {
        self.meets_conditions(package)
            && !self.except.iter().any(|pattern| pattern.matches(package))
    }

    /// The named groups containing `package`, from one referred to by this group down to the
    /// innermost, taking the first in written order at each step. Empty if the group refers to
    /// no named group containing `package`.
    pub(crate) fn group_chain(&self, package: &Package) -> Vec<&str> {
        let mut chain = Vec::new();
        let mut group = self;
        while let Some(named) = group
            .groups
            .iter()
            .flatten()
            .find(|named| named.group.matches(package))
        {
            chain.push(named.name.as_str());
            group = &named.group;
        }
        chain
    }

    /// Whether the group has `workspace = true`, so it claims to hold members, and is checked
    /// against them.
    pub(crate) fn claims_members(&self) -> bool {
        self.workspace == Some(true)
    }

    /// Whether the group refers directly to any of the named groups in `names`.
    fn refers_to_any(&self, names: &BTreeSet<String>) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|named| names.contains(&named.name))
    }

    /// Whether `package` meets all of the group's conditions, ignoring `except`.
    fn meets_conditions(&self, package: &Package) -> bool {
        self.groups
            .as_ref()
            .is_none_or(|groups| groups.iter().any(|named| named.group.matches(package)))
            && self
                .names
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

    /// Errors for a group which matches no workspace member, or has a part with no effect on
    /// which members it matches, as described on [`ConfigError::GroupMatchesNoMembers`],
    /// [`ConfigError::ReferenceMatchesNoMembers`], [`ConfigError::PatternMatchesNoMembers`] and
    /// [`ConfigError::ExceptMatchesNoMembers`].
    ///
    /// Only a group claiming to hold members is checked: one with `workspace = true`, or a
    /// rule's `from`, whose crates are only checked if they're members.
    pub(crate) fn member_errors(&self, id: &GroupId, members: &[&Package]) -> Vec<ConfigError> {
        if !members.iter().any(|member| self.matches(member)) {
            return vec![ConfigError::GroupMatchesNoMembers { group: id.clone() }];
        }
        let unmatched_references = self.groups.iter().flatten().filter(|named| {
            !members
                .iter()
                .any(|member| named.group.matches(member) && self.meets_flags(member))
        });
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
        unmatched_references
            .map(|named| ConfigError::ReferenceMatchesNoMembers {
                group: id.clone(),
                name: named.name.clone(),
            })
            .chain(
                unmatched_names.map(|pattern| ConfigError::PatternMatchesNoMembers {
                    group: id.clone(),
                    pattern: pattern.pattern.clone(),
                }),
            )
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
