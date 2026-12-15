//! Rendering a [`Report`] for people to read, as described on it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::search::path_kind;
use super::{Hop, OptionalHop, Report, Violation};
use crate::graph::EdgeKind;
use crate::rule::{ExceptionLocation, KNOWN_VIOLATIONS_FILE, PathKind};

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Blocks are separated by a blank line, with no newline after the last.
        let mut separator = "";
        if !self.warnings.is_empty() {
            for warning in &self.warnings {
                write!(f, "{separator}warning: {warning}")?;
                separator = "\n";
            }
            separator = "\n\n";
        }
        let caused = self.caused();
        for block in blocks(&self.violations) {
            f.write_str(separator)?;
            self.fmt_block(&block, &caused, f)?;
            separator = "\n\n";
        }
        for unused in &self.unused_exceptions {
            let (kind, entry) = match unused.location {
                ExceptionLocation::Allow => ("exception", "the `allow` entry".to_owned()),
                ExceptionLocation::KnownViolations => (
                    "known violation",
                    format!("the entry in {KNOWN_VIOLATIONS_FILE}"),
                ),
            };
            write!(
                f,
                "{separator}error[{}]: unused {kind} for {} → {}\n  \
                 {entry} matches no violation; remove it",
                unused.rule, unused.source, unused.target,
            )?;
            separator = "\n\n";
        }
        let mut counts = Vec::new();
        if !self.violations.is_empty() {
            let rules: BTreeSet<&str> = self.violations.iter().map(Violation::rule).collect();
            counts.push(format!(
                "{} of {}",
                count(self.violations.len(), "violation"),
                count(rules.len(), "rule"),
            ));
        }
        if !self.unused_exceptions.is_empty() {
            counts.push(count(self.unused_exceptions.len(), "unused exception"));
        }
        if !counts.is_empty() {
            write!(f, "{separator}{}", counts.join(", "))?;
        }
        Ok(())
    }
}

/// `violations` grouped into blocks, as described on [`Report`], each a list of indexes into
/// `violations`. Blocks are ordered by rule, then by their first source, then by target, and each
/// block's violations by source. A violation [caused by](Violation::caused_by) another is in no
/// block, since it's listed in the other's.
pub(super) fn blocks(violations: &[Violation]) -> Vec<Vec<usize>> {
    // The violations are ordered by rule, then source, then target, so the blocks are in order of
    // their first violation.
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    let mut indexes = BTreeMap::new();
    for (index, violation) in violations.iter().enumerate() {
        if violation.caused_by.is_some() {
            continue;
        }
        let key = (
            violation.rule.as_str(),
            violation.target.as_str(),
            violation.target_version.as_str(),
        );
        match indexes.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(blocks.len());
                blocks.push(vec![index]);
            }
            Entry::Occupied(entry) => blocks[*entry.get()].push(index),
        }
    }
    blocks
}

/// The index of the violation whose path is shown as the example of `block`, a block of
/// `violations` as made by [`blocks`]: the first of those with the shortest path, which is from the
/// first source by name. `None` if `block` is empty.
pub(super) fn example(violations: &[Violation], block: &[usize]) -> Option<usize> {
    block
        .iter()
        .copied()
        .min_by_key(|&index| violations[index].path.len())
}

/// The targets of the violations caused by each violation, as (name, version, groups), keyed by
/// the rule and the causing violation's target, as (rule, name, version).
type Caused<'a> = BTreeMap<(&'a str, &'a str, &'a str), BTreeSet<(&'a str, &'a str, &'a [String])>>;

/// Writes a target's named groups, outermost first, such as ` (infrastructure › sql)`, or nothing
/// if it's in none.
fn fmt_groups(groups: &[String], f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if groups.is_empty() {
        Ok(())
    } else {
        write!(f, " ({})", groups.join(" › "))
    }
}

impl Report {
    /// Writes a block of violations, as made by [`blocks`], which is never empty.
    fn fmt_block(
        &self,
        block: &[usize],
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let Some(example) = example(&self.violations, block) else {
            return Ok(());
        };
        let example = &self.violations[example];
        let block: Vec<&Violation> = block.iter().map(|&index| &self.violations[index]).collect();
        let block = block.as_slice();
        let target = self.crate_name(&example.target, &example.target_version);
        write!(f, "error[{}]: ", example.rule)?;
        if let [violation] = block {
            let source = self.crate_name(&violation.source, &violation.source_version);
            write!(f, "{source} depends on {target}")?;
        } else {
            write!(f, "{} depend on {target}", count(block.len(), "member"))?;
        }
        fmt_groups(&example.target_groups, f)?;
        let ways_in = ways_in_by_member(block);
        let several_ways = ways_in.values().map(BTreeMap::len).sum::<usize>() > 1;
        let show_ways = block.len() > 1 || several_ways;
        f.write_str(if show_ways { "\n  e.g. " } else { "\n  " })?;
        f.write_str(&self.crate_name(&example.source, &example.source_version))?;
        for (index, hop) in example.path.iter().enumerate() {
            write!(f, " → {}", self.crate_name(&hop.name, &hop.version))?;
            if example.kind_hop == Some(index) {
                f.write_str(kind_label(example.kind))?;
            }
        }
        for optional in &example.optional_hops {
            self.fmt_optional_hop(example, optional, f)?;
        }
        if show_ways {
            f.write_str("\n  brought in by:")?;
            for (member, dependencies) in ways_in {
                self.fmt_ways_in(example, member, &dependencies, f)?;
            }
        }
        self.fmt_also_brings_in(example, caused, f)?;
        write!(f, "\n  reason: {}", example.reason)
    }

    /// The targets of the violations [caused by](Violation::caused_by) each violation.
    fn caused(&self) -> Caused<'_> {
        let mut caused = Caused::new();
        for violation in &self.violations {
            if let Some(cause) = &violation.caused_by {
                caused
                    .entry((&violation.rule, &cause.name, &cause.version))
                    .or_default()
                    .insert((
                        &violation.target,
                        &violation.target_version,
                        violation.target_groups.as_slice(),
                    ));
            }
        }
        caused
    }

    /// Writes the targets of the violations caused by `example`'s, if there are any, by name.
    fn fmt_also_brings_in(
        &self,
        example: &Violation,
        caused: &Caused<'_>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let key = (
            example.rule.as_str(),
            example.target.as_str(),
            example.target_version.as_str(),
        );
        let Some(caused) = caused.get(&key) else {
            return Ok(());
        };
        let mut separator = "\n  also brings in: ";
        for &(name, version, groups) in caused {
            write!(f, "{separator}{}", self.crate_name(name, version))?;
            fmt_groups(groups, f)?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes one line of a block's ways in: `member`, which depends on each of `dependencies` by
    /// an edge of the given kind. If one of them is the block's target, the member is marked as
    /// depending on it directly, as in `- lib (directly), and via codec-compat`.
    fn fmt_ways_in(
        &self,
        example: &Violation,
        member: &Hop,
        dependencies: &BTreeMap<&Hop, EdgeKind>,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let is_target =
            |hop: &Hop| hop.name == example.target && hop.version == example.target_version;
        write!(
            f,
            "\n  - {}",
            self.crate_name(&member.name, &member.version)
        )?;
        let mut via = dependencies
            .iter()
            .filter(|(hop, _)| !is_target(hop))
            .peekable();
        if let Some((_, kind)) = dependencies.iter().find(|(hop, _)| is_target(hop)) {
            let kind = match path_kind(*kind) {
                PathKind::Normal => "",
                PathKind::Build => ", build",
                PathKind::Dev => ", dev",
            };
            write!(f, " (directly{kind})")?;
            if via.peek().is_some() {
                f.write_str(", and")?;
            }
        }
        let mut separator = " via ";
        for (hop, kind) in via {
            write!(
                f,
                "{separator}{}{}",
                self.crate_name(&hop.name, &hop.version),
                edge_kind_label(*kind)
            )?;
            separator = ", ";
        }
        Ok(())
    }

    /// Writes the features turning on an optional hop of `example`'s path.
    fn fmt_optional_hop(
        &self,
        example: &Violation,
        optional: &OptionalHop,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let (from_name, from_version) = match optional.index.checked_sub(1) {
            Some(previous) => (
                &example.path[previous].name,
                &example.path[previous].version,
            ),
            None => (&example.source, &example.source_version),
        };
        let hop = &example.path[optional.index];
        let dependency = self.crate_name(&hop.name, &hop.version);
        write!(
            f,
            "\n  {}'s optional dependency on {dependency} is turned on by:\n    ",
            self.crate_name(from_name, from_version)
        )?;
        for (crate_, features) in &optional.chain {
            f.write_str(&self.crate_name(&crate_.name, &crate_.version))?;
            if !features.is_empty() {
                write!(f, "[{}]", features.join(" → "))?;
            }
            f.write_str(" → ")?;
        }
        f.write_str(&dependency)?;
        // The chain starts at the source, so features of its first crate are the source's own.
        if let Some((source, features)) = optional.chain.first()
            && !features.is_empty()
        {
            let source = self.crate_name(&source.name, &source.version);
            write!(f, " ({source} is checked with all of its features on)")?;
        }
        Ok(())
    }

    /// A crate's name, with its version if the graph has more than one version of it.
    fn crate_name(&self, name: &str, version: &str) -> String {
        if self.ambiguous_names.contains(name) {
            format!("{name}@{version}")
        } else {
            name.to_owned()
        }
    }
}

/// The label of a path of `kind`, such as " (dev)". A normal path has none.
fn kind_label(kind: PathKind) -> &'static str {
    match kind {
        PathKind::Normal => "",
        PathKind::Build => " (build)",
        PathKind::Dev => " (dev)",
    }
}

/// The label after a way in by an edge of `kind`, such as " (build)". A normal edge has none.
fn edge_kind_label(kind: EdgeKind) -> &'static str {
    kind_label(path_kind(kind))
}

/// The ways in of a block's violations, by member, then dependency. Where a member has several
/// edges to a dependency, the kind is the most serious of them.
fn ways_in_by_member<'a>(
    block: &[&'a Violation],
) -> BTreeMap<&'a Hop, BTreeMap<&'a Hop, EdgeKind>> {
    let mut by_member: BTreeMap<&Hop, BTreeMap<&Hop, EdgeKind>> = BTreeMap::new();
    for way in block.iter().flat_map(|violation| &violation.ways_in) {
        by_member
            .entry(&way.member)
            .or_default()
            .entry(&way.dependency)
            .and_modify(|kind| *kind = (*kind).min(way.kind))
            .or_insert(way.kind);
    }
    by_member
}

/// `n` of `noun`, such as "1 rule" or "2 rules".
fn count(n: usize, noun: &str) -> String {
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{plural}")
}
