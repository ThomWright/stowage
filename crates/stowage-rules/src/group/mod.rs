//! Groups: selectors over the packages in a graph, either named in `[groups]` or written inline
//! in a rule.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use semver::{Version, VersionReq};
use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use toml::Spanned;
use wildmatch::WildMatch;

use crate::de::{self, Expected, StringOrList, Strings};
use crate::diagnostic::{ConfigError, GroupId, Place, PlacedError};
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
    pub(crate) group: Option<Strings>,
    #[serde(default, deserialize_with = "names")]
    pub(crate) name: Option<Strings>,
    pub(crate) version: Option<Spanned<String>>,
    pub(crate) workspace: Option<bool>,
    pub(crate) bin: Option<bool>,
    #[serde(default, deserialize_with = "except")]
    pub(crate) except: Option<Spanned<SelectorDef>>,
}

impl GroupDef {
    /// Returns whether the definition has any of the conditions which limit what it matches.
    fn has_conditions(&self) -> bool {
        self.group.is_some()
            || self.name.is_some()
            || self.version.is_some()
            || self.workspace.is_some()
            || self.bin.is_some()
    }

    /// Returns the names of the groups referred to by the definition, including those in its
    /// `except`.
    pub(crate) fn references(&self) -> impl Iterator<Item = &String> {
        let except: Box<dyn Iterator<Item = &String>> =
            match self.except.as_ref().map(Spanned::get_ref) {
                Some(SelectorDef::Group(def)) => Box::new(def.references()),
                Some(SelectorDef::Names(_)) | None => Box::new(std::iter::empty()),
            };
        self.group
            .iter()
            .flat_map(Spanned::get_ref)
            .map(Spanned::get_ref)
            .chain(except)
    }
}

/// A selector as written: a package name or a list of them, or a table with a group's keys.
#[derive(Debug)]
pub(crate) enum SelectorDef {
    /// Package names, each a glob.
    Names(Strings),
    /// A table with a group's keys.
    Group(Box<GroupDef>),
}

/// Words the errors for a group's `group`.
struct GroupNames;

impl Expected for GroupNames {
    const ITEM: &'static str = "a group name";
    const VALUE: &'static str = "a group name or a list of them";
    const TABLE: &'static str = "`group` takes a group name or a list of them";
}

/// Words the errors for a group's `name`.
struct Names;

impl Expected for Names {
    const ITEM: &'static str = "a glob string";
    const VALUE: &'static str = "a glob string or a list of them";
    const TABLE: &'static str =
        "table matchers like `{ regex = \"...\" }` aren't supported; use a glob string";
}

/// Words the errors for a selector which is a list of package names.
struct PackageNames;

impl Expected for PackageNames {
    const ITEM: &'static str = "a package name";
    const VALUE: &'static str = "a package name or a list of them";
    const TABLE: &'static str = "a list here takes package names only; to refer to several named groups, write `{ group = [...] }`";
}

fn group_names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Strings>, D::Error> {
    de::strings::<GroupNames, D>(deserializer).map(Some)
}

fn names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Strings>, D::Error> {
    de::strings::<Names, D>(deserializer).map(Some)
}

fn except<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Spanned<SelectorDef>>, D::Error> {
    selector(deserializer).map(Some)
}

/// Deserialises a rule's `packages`, `from` or `to` when the key is there: a package name or a list
/// of them (shorthand for a group with just `name`), or a table with a group's keys.
pub(crate) fn optional_selector<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Spanned<GroupDef>>, D::Error> {
    let selector = selector(deserializer)?;
    let span = selector.span();
    let def = match selector.into_inner() {
        SelectorDef::Names(names) => GroupDef {
            name: Some(names),
            ..GroupDef::default()
        },
        SelectorDef::Group(def) => *def,
    };
    Ok(Some(Spanned::new(span, def)))
}

fn selector<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Spanned<SelectorDef>, D::Error> {
    let selector = Spanned::<UnspannedSelector>::deserialize(deserializer)?;
    let span = selector.span();
    let def = match selector.into_inner() {
        UnspannedSelector::Names(names) => SelectorDef::Names(names.into_strings(span.clone())),
        UnspannedSelector::Group(def) => SelectorDef::Group(def),
    };
    Ok(Spanned::new(span, def))
}

/// A [`SelectorDef`] before a name written on its own is given its span, which is the whole selector's.
enum UnspannedSelector {
    Names(StringOrList),
    Group(Box<GroupDef>),
}

impl<'de> Deserialize<'de> for UnspannedSelector {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(SelectorVisitor)
    }
}

struct SelectorVisitor;

impl<'de> Visitor<'de> for SelectorVisitor {
    type Value = UnspannedSelector;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a package name, a list of them, or a table")
    }

    fn visit_str<E: Error>(self, name: &str) -> Result<UnspannedSelector, E> {
        Ok(UnspannedSelector::Names(StringOrList::String(
            name.to_owned(),
        )))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<UnspannedSelector, A::Error> {
        de::list::<PackageNames, A>(seq)
            .map(|names| UnspannedSelector::Names(StringOrList::List(names)))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<UnspannedSelector, A::Error> {
        GroupDef::deserialize(MapAccessDeserializer::new(map))
            .map(|def| UnspannedSelector::Group(Box::new(def)))
    }
}

/// A selector over packages. A package is in the group if it meets all of the group's
/// conditions, and isn't in its `except`.
#[derive(Debug)]
pub(crate) struct Group {
    /// The package is in at least one of these named groups.
    groups: Option<Vec<NamedGroup>>,
    /// The package's name matches at least one of these.
    names: Option<Vec<NamePattern>>,
    /// The package's version meets this requirement, by Cargo's rules. So a prerelease meets it
    /// only if it names a prerelease of the same release.
    version: Option<VersionReq>,
    /// The package is, or isn't, a workspace member.
    workspace: Option<bool>,
    /// The package has, or doesn't have, a bin target.
    bin: Option<bool>,
    /// The package isn't in this group.
    except: Option<Box<Group>>,
    /// Where the group is in the config file: the name of a named group, or the definition of any
    /// other. Only the header, for a definition which is a table of its own.
    span: Range<usize>,
}

/// A named group referred to by another group, or by a rule.
#[derive(Debug)]
struct NamedGroup {
    name: String,
    /// Where the group is referred to, in the config file.
    span: Range<usize>,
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

/// A glob over package names: `*` matches any run of characters, and `?` matches exactly one.
///
/// Names are compared the way crates.io decides whether two names are the same crate: ignoring
/// case, and treating `-` and `_` as the same. So `serde_json` matches `serde-json`, and
/// `*-tests` matches `orders_tests`.
#[derive(Debug)]
struct NamePattern {
    /// The pattern as written.
    pattern: String,
    /// Where the pattern is in the config file.
    span: Range<usize>,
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
    /// Returns the valid groups, plus an error for each problem in the others. Groups referring to
    /// each other in a cycle get one error for the cycle, and no other errors. Groups referring to
    /// an invalid group are invalid, but get no error for it.
    pub(crate) fn new(mut defs: BTreeMap<Spanned<String>, GroupDef>) -> (Self, Vec<PlacedError>) {
        let mut errors = Vec::new();
        let defined = defs.keys().map(|name| name.get_ref().clone()).collect();
        defs.retain(|name, _| {
            let valid = is_valid_name(name.get_ref());
            if !valid {
                errors.push(
                    ConfigError::InvalidGroupName {
                        group: name.get_ref().clone(),
                    }
                    .at(name.span()),
                );
            }
            valid
        });
        for cycle in cycles(&defs) {
            let mut spans = cycle
                .iter()
                .filter_map(|name| defs.remove_entry(name.as_str()))
                .map(|(name, _)| name.span());
            if let Some(first) = spans.next() {
                let place = Place::from(first).with_related(spans);
                errors.push(ConfigError::GroupCycle { groups: cycle }.at(place));
            }
        }
        let mut groups = Self {
            valid: BTreeMap::new(),
            defined,
            order: Vec::new(),
        };
        while let Some(name) = defs.keys().next().cloned() {
            groups.build(name.get_ref(), &mut defs, &mut errors);
        }
        (groups, errors)
    }

    /// Validates the group `name`, if it's still in `defs`, after the groups it refers to.
    fn build(
        &mut self,
        name: &str,
        defs: &mut BTreeMap<Spanned<String>, GroupDef>,
        errors: &mut Vec<PlacedError>,
    ) {
        let Some((spanned_name, def)) = defs.remove_entry(name) else {
            return;
        };
        let referred: Vec<String> = def.references().cloned().collect();
        for name in &referred {
            self.build(name, defs, errors);
        }
        let id = GroupId::Named(name.to_owned());
        if let Some(group) = Group::new(
            &id,
            spanned_name.span(),
            def,
            &|name| self.resolve(name),
            errors,
        ) {
            self.valid.insert(name.to_owned(), Arc::new(group));
            self.order.push(name.to_owned());
        }
    }

    /// Checks each group with `workspace = true` against the workspace's `members`, as
    /// described on [`Group::member_errors`].
    ///
    /// A group which fails, or refers to one which did, is no longer valid, so the groups and
    /// rules using it get no extra errors for the same cause.
    pub(crate) fn check_members(&mut self, members: &[&Package]) -> Vec<PlacedError> {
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

    /// Finds what the group name `name` refers to.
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

    /// Returns the name of every valid group, in name order.
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.valid.keys().map(String::as_str)
    }
}

/// Finds the sets of groups among `defs` which refer to each other in a cycle, including a group
/// referring to itself. Each set is in name order, and the sets are ordered by their first group.
fn cycles(defs: &BTreeMap<Spanned<String>, GroupDef>) -> Vec<Vec<String>> {
    let reached: BTreeMap<&str, BTreeSet<&str>> = defs
        .keys()
        .map(Spanned::get_ref)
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

/// Finds the groups among `defs` reached from the group `start` by following references. `start` is
/// among them only if it's on a cycle.
fn reachable<'a>(
    defs: &'a BTreeMap<Spanned<String>, GroupDef>,
    start: &'a str,
) -> BTreeSet<&'a str> {
    let mut reached = BTreeSet::new();
    let mut to_visit = vec![start];
    while let Some(current) = to_visit.pop() {
        let referred = defs.get(current).into_iter().flat_map(GroupDef::references);
        for name in referred {
            if let Some((name, _)) = defs.get_key_value(name.as_str())
                && reached.insert(name.get_ref().as_str())
            {
                to_visit.push(name.get_ref());
            }
        }
    }
    reached
}

impl Group {
    /// Validates a group, adding each problem to `errors` against `id`. `resolve` finds the
    /// named groups it refers to. `span` is what's reported for an error about the group as a
    /// whole.
    ///
    /// Returns the group if it's valid, or `None` if it isn't, or refers to an invalid group.
    pub(crate) fn new(
        id: &GroupId,
        span: Range<usize>,
        def: GroupDef,
        resolve: &dyn Fn(&str) -> Reference,
        errors: &mut Vec<PlacedError>,
    ) -> Option<Self> {
        if !def.has_conditions() {
            errors.push(ConfigError::GroupHasNoConditions { group: id.clone() }.at(span));
            return None;
        }
        Self::new_with_conditions(id, span, def, resolve, errors)
    }

    /// Validates a group known to have at least one condition, as described on [`Group::new`].
    fn new_with_conditions(
        id: &GroupId,
        span: Range<usize>,
        def: GroupDef,
        resolve: &dyn Fn(&str) -> Reference,
        errors: &mut Vec<PlacedError>,
    ) -> Option<Self> {
        let GroupDef {
            group: references,
            name: names,
            version,
            workspace,
            bin,
            except,
        } = def;
        let errors_before = errors.len();
        let mut resolved = true;
        let groups = match references {
            Some(references) if references.get_ref().is_empty() => {
                errors
                    .push(ConfigError::EmptyGroupList { group: id.clone() }.at(references.span()));
                None
            }
            Some(references) => {
                let mut groups = Vec::new();
                for name in references.into_inner() {
                    let span = name.span();
                    let name = name.into_inner();
                    match resolve(&name) {
                        Reference::Valid(group) => groups.push(NamedGroup { name, span, group }),
                        Reference::Invalid => resolved = false,
                        Reference::Unknown => errors.push(
                            ConfigError::UnknownGroup {
                                group: id.clone(),
                                name,
                            }
                            .at(span),
                        ),
                    }
                }
                Some(groups)
            }
            None => None,
        };
        let names = match names {
            Some(patterns) if patterns.get_ref().is_empty() => {
                errors.push(ConfigError::EmptyNameList { group: id.clone() }.at(patterns.span()));
                None
            }
            Some(patterns) => Some(NamePattern::parse_all(id, patterns.into_inner(), errors)),
            None => None,
        };
        let version = version.and_then(|version| {
            VersionReq::parse(version.get_ref())
                .map_err(|error| {
                    let span = version.span();
                    errors.push(
                        ConfigError::InvalidVersion {
                            group: id.clone(),
                            version: version.into_inner(),
                            problem: error.to_string(),
                        }
                        .at(span),
                    );
                })
                .ok()
        });
        let except = except.and_then(|except| {
            let span = except.span();
            let def = match except.into_inner() {
                SelectorDef::Names(patterns) if patterns.get_ref().is_empty() => {
                    errors.push(ConfigError::EmptyExceptList { group: id.clone() }.at(span));
                    return None;
                }
                SelectorDef::Names(patterns) => GroupDef {
                    name: Some(patterns),
                    ..GroupDef::default()
                },
                SelectorDef::Group(def) if !def.has_conditions() => {
                    errors.push(ConfigError::ExceptHasNoConditions { group: id.clone() }.at(span));
                    return None;
                }
                SelectorDef::Group(def) => *def,
            };
            let except = Self::new_with_conditions(id, span, def, resolve, errors);
            resolved &= except.is_some();
            except.map(Box::new)
        });
        (resolved && errors.len() == errors_before).then_some(Self {
            groups,
            names,
            version,
            workspace,
            bin,
            except,
            span,
        })
    }

    /// Returns whether `package` is in the group.
    pub(crate) fn matches(&self, package: &Package) -> bool {
        self.meets_conditions(package)
            && !self
                .except
                .as_ref()
                .is_some_and(|except| except.matches(package))
    }

    /// Finds the named groups containing `package`, from one referred to by this group down to the
    /// innermost, taking the first in written order at each step. Empty if the group doesn't refer
    /// to any named group containing `package`.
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

    /// Returns whether the group has `workspace = true`, so it claims to hold members, and is
    /// checked against them.
    pub(crate) fn claims_members(&self) -> bool {
        self.workspace == Some(true)
    }

    /// Returns whether the group, its `except`, or a named group either refers to has a `version`
    /// condition.
    pub(crate) fn chooses_by_version(&self) -> bool {
        self.version.is_some()
            || self
                .groups
                .iter()
                .flatten()
                .any(|named| named.group.chooses_by_version())
            || self
                .except
                .as_ref()
                .is_some_and(|except| except.chooses_by_version())
    }

    /// Returns whether the group refers directly to any of the named groups in `names`, including
    /// in its `except`.
    fn refers_to_any(&self, names: &BTreeSet<String>) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|named| names.contains(&named.name))
            || self
                .except
                .as_ref()
                .is_some_and(|except| except.refers_to_any(names))
    }

    /// Returns whether `package` meets all of the group's conditions, ignoring `except`.
    fn meets_conditions(&self, package: &Package) -> bool {
        self.groups
            .as_ref()
            .is_none_or(|groups| groups.iter().any(|named| named.group.matches(package)))
            && self
                .names
                .as_ref()
                .is_none_or(|names| names.iter().any(|pattern| pattern.matches(package)))
            && self.meets_other_conditions(package)
    }

    /// Returns whether `package` meets the group's `workspace`, `bin` and `version` conditions.
    fn meets_other_conditions(&self, package: &Package) -> bool {
        self.workspace
            .is_none_or(|workspace| workspace == package.workspace_member)
            && self.bin.is_none_or(|bin| bin == package.has_bin)
            && self.version.as_ref().is_none_or(|requirement| {
                Version::parse(package.version()).is_ok_and(|version| requirement.matches(&version))
            })
    }

    /// Finds the errors for a group which doesn't match any workspace member, or has a part with no
    /// effect on which members it matches, as described on [`ConfigError::GroupMatchesNoMembers`],
    /// [`ConfigError::ReferenceMatchesNoMembers`] and [`ConfigError::PatternMatchesNoMembers`]. Its
    /// `except` is checked as described on [`Group::except_errors`].
    ///
    /// Only a group claiming to hold members is checked: one with `workspace = true`, or a
    /// rule's `from`, whose packages are only checked if they're members.
    pub(crate) fn member_errors(&self, id: &GroupId, members: &[&Package]) -> Vec<PlacedError> {
        if !members.iter().any(|member| self.matches(member)) {
            return vec![
                ConfigError::GroupMatchesNoMembers { group: id.clone() }.at(self.span.clone()),
            ];
        }
        let unmatched_references = self.unmatched_references(members).map(|named| {
            ConfigError::ReferenceMatchesNoMembers {
                group: id.clone(),
                name: named.name.clone(),
            }
            .at(named.span.clone())
        });
        let unmatched_names = self.unmatched_names(members).map(|pattern| {
            ConfigError::PatternMatchesNoMembers {
                group: id.clone(),
                pattern: pattern.pattern.clone(),
            }
            .at(pattern.span.clone())
        });
        let mut errors: Vec<PlacedError> = unmatched_references.chain(unmatched_names).collect();
        if let Some(except) = &self.except {
            errors.extend(except.except_errors(id, &self.members_meeting_conditions(members)));
        }
        errors
    }

    /// Finds the errors for a group's `except` which has a part leaving out none of `members`, the
    /// workspace members meeting the group's conditions. The parts are the `except`'s references
    /// and name patterns, as described on [`ConfigError::ExceptReferenceMatchesNoMembers`] and
    /// [`ConfigError::ExceptMatchesNoMembers`], or the `except` as a whole if it has neither. An
    /// `except` inside it is checked as a whole. Each error is against `id`, the group's.
    fn except_errors(&self, id: &GroupId, members: &[&Package]) -> Vec<PlacedError> {
        let leaves_out_none = |except: &Self| {
            ConfigError::ExceptLeavesOutNoMembers { group: id.clone() }.at(except.span.clone())
        };
        let mut errors: Vec<PlacedError> = if self.groups.is_none() && self.names.is_none() {
            let leaves_out_any = members.iter().any(|member| self.matches(member));
            (!leaves_out_any)
                .then(|| leaves_out_none(self))
                .into_iter()
                .collect()
        } else {
            let unmatched_references = self.unmatched_references(members).map(|named| {
                ConfigError::ExceptReferenceMatchesNoMembers {
                    group: id.clone(),
                    name: named.name.clone(),
                }
                .at(named.span.clone())
            });
            let unmatched_names = self.unmatched_names(members).map(|pattern| {
                ConfigError::ExceptMatchesNoMembers {
                    group: id.clone(),
                    pattern: pattern.pattern.clone(),
                }
                .at(pattern.span.clone())
            });
            unmatched_references.chain(unmatched_names).collect()
        };
        if let Some(nested) = &self.except {
            let nested_leaves_out_any = self
                .members_meeting_conditions(members)
                .iter()
                .any(|member| nested.matches(member));
            if !nested_leaves_out_any {
                errors.push(leaves_out_none(nested));
            }
        }
        errors
    }

    /// Finds the workspace members among `members` meeting the group's conditions, ignoring
    /// `except`.
    fn members_meeting_conditions<'a>(&self, members: &[&'a Package]) -> Vec<&'a Package> {
        members
            .iter()
            .copied()
            .filter(|member| self.meets_conditions(member))
            .collect()
    }

    /// Finds the groups referred to by the group which hold none of `members` meeting its
    /// `workspace`, `bin` and `version` conditions.
    fn unmatched_references<'a>(
        &'a self,
        members: &'a [&Package],
    ) -> impl Iterator<Item = &'a NamedGroup> {
        self.groups.iter().flatten().filter(|named| {
            !members
                .iter()
                .any(|member| named.group.matches(member) && self.meets_other_conditions(member))
        })
    }

    /// Finds the group's name patterns which don't match any of `members` meeting its
    /// `workspace`, `bin` and `version` conditions.
    fn unmatched_names<'a>(
        &'a self,
        members: &'a [&Package],
    ) -> impl Iterator<Item = &'a NamePattern> {
        self.names.iter().flatten().filter(|pattern| {
            !members
                .iter()
                .any(|member| pattern.matches(member) && self.meets_other_conditions(member))
        })
    }
}

/// Returns whether `name` is allowed as the name of a group or rule: ASCII letters, digits, `-`
/// and `_`.
pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl NamePattern {
    /// Parses each of `patterns`, adding an error to `errors` for each that's invalid.
    fn parse_all(
        id: &GroupId,
        patterns: Vec<Spanned<String>>,
        errors: &mut Vec<PlacedError>,
    ) -> Vec<Self> {
        patterns
            .into_iter()
            .filter_map(|pattern| {
                let span = pattern.span();
                Self::parse(id, pattern)
                    .map_err(|error| errors.push(error.at(span)))
                    .ok()
            })
            .collect()
    }

    /// Parses a name pattern, rejecting an empty pattern, a `!` prefix, and characters which
    /// can't appear in a package name.
    ///
    /// Rejecting those characters means syntax such as `[abc]` or `{a,b}` fails loudly instead of
    /// silently matching nothing, and adding that syntax later can't change what an existing
    /// pattern matches.
    fn parse(id: &GroupId, pattern: Spanned<String>) -> Result<Self, ConfigError> {
        let span = pattern.span();
        let pattern = pattern.into_inner();
        let group = || id.clone();
        if pattern.is_empty() {
            return Err(ConfigError::EmptyPattern { group: group() });
        }
        // Package names can't contain `!`, so this is someone negating the way other tools do, and
        // deserves a pointer to `except`.
        if pattern.starts_with('!') {
            return Err(ConfigError::PrefixNegation {
                group: group(),
                pattern,
            });
        }
        if let Some(character) = pattern
            .chars()
            .find(|&c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '*' | '?')))
        {
            return Err(ConfigError::InvalidPattern {
                group: group(),
                pattern,
                character,
            });
        }
        Ok(Self {
            glob: WildMatch::new(&normalise(&pattern)),
            pattern,
            span,
        })
    }

    fn matches(&self, package: &Package) -> bool {
        self.glob.matches(&normalise(package.name()))
    }
}

/// Returns the form of a package name used for comparison, as described on [`NamePattern`].
pub(crate) fn normalise(name: &str) -> String {
    name.to_ascii_lowercase().replace('_', "-")
}
