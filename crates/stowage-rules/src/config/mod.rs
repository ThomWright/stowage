//! A Stowage config (`stowage.toml`): its groups and rules, validated against a workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::Deserialize;
use toml::Spanned;

use crate::analysis;
use crate::diagnostic::{ConfigError, ConfigErrors, ConfigWarning, PlacedError};
use crate::graph::Package;
use crate::group::{GroupDef, Groups};
use crate::report::Report;
use crate::rule::{KnownViolationDef, Rule, RuleDef};
use crate::workspace::Workspace;

/// The groups and rules of a config, validated against a workspace.
#[derive(Debug)]
pub struct Config {
    rules: Vec<Rule>,
    warnings: Vec<ConfigWarning>,
}

#[cfg(test)]
mod tests;

/// The config file, at the workspace root or in its `.config` directory.
const CONFIG_FILE: &str = "stowage.toml";

/// The file of known violations, next to the config file.
pub(crate) const KNOWN_VIOLATIONS_FILE: &str = "stowage-violations.toml";

/// The directory, under the workspace root, for tools' config files.
const CONFIG_DIR: &str = ".config";

/// Why a workspace's config couldn't be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadConfigError {
    /// There's no `stowage.toml` at the workspace root, or in its `.config` directory.
    #[error("no {CONFIG_FILE} at {}, or in its {CONFIG_DIR} directory", root.display())]
    Missing {
        /// The workspace root.
        root: PathBuf,
    },
    /// There's a `stowage.toml` at the workspace root and in its `.config` directory, so it isn't
    /// clear which is meant.
    #[error(
        "there's a {CONFIG_FILE} at {} and in its {CONFIG_DIR} directory; remove one, so it's \
         clear which is used",
        root.display()
    )]
    InBothPlaces {
        /// The workspace root.
        root: PathBuf,
    },
    /// A config file couldn't be read, including when there's no file at a path given to
    /// [`Config::load_from`].
    #[error("couldn't read {}: {error}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// Why it couldn't be read.
        error: io::Error,
    },
    /// A config file isn't valid for the workspace.
    #[error("{} is invalid:\n\n{}", path.display(), errors.in_file(path))]
    Invalid {
        /// The file.
        path: PathBuf,
        /// Every problem found in the file.
        errors: ConfigErrors,
    },
}

/// A known violations file as written, before validation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownViolationsDef {
    #[serde(default)]
    violation: Vec<Spanned<KnownViolationDef>>,
}

/// A config file as written, before validation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigDef {
    #[serde(default)]
    groups: BTreeMap<Spanned<String>, GroupDef>,
    #[serde(default)]
    forbid: Vec<RuleDef>,
}

impl Config {
    /// Reads the config of `workspace`, and validates it against `workspace`, as
    /// [`parse`](Self::parse) does. The config is in `stowage.toml`, at the workspace root or in
    /// its `.config` directory, plus any known violations of its rules in
    /// `stowage-violations.toml` next to it, which may be left out.
    ///
    /// # Errors
    ///
    /// If there's no `stowage.toml`, or one in both places, a file can't be read, or a file isn't
    /// valid. Problems with `stowage.toml` are reported before its known violations are read.
    pub fn load(workspace: &Workspace) -> Result<Self, LoadConfigError> {
        Self::load_from(Self::find(workspace)?, workspace)
    }

    /// Finds the config file of `workspace`: `stowage.toml`, at the workspace root or in its
    /// `.config` directory.
    ///
    /// # Errors
    ///
    /// If there's no `stowage.toml`, or one in both places.
    pub fn find(workspace: &Workspace) -> Result<PathBuf, LoadConfigError> {
        let root = workspace.root();
        let mut found = Vec::new();
        for candidate in config_candidates(root) {
            if exists(&candidate)? {
                found.push(candidate);
            }
        }
        choose_config(root, &found)
    }

    /// Returns where the known violations are for the config file at `config`:
    /// `stowage-violations.toml` next to it, whether or not there's a file there.
    pub fn known_violations_path(config: impl AsRef<Path>) -> PathBuf {
        config.as_ref().with_file_name(KNOWN_VIOLATIONS_FILE)
    }

    /// Reads the config at `path`, and validates it against `workspace`, as
    /// [`parse`](Self::parse) does. The file can have any name, and be outside the workspace. Any
    /// known violations of its rules are in `stowage-violations.toml` next to it, which may be
    /// left out.
    ///
    /// To find the workspace's own config, use [`load`](Self::load).
    ///
    /// # Errors
    ///
    /// If there's no file at `path`, a file can't be read, or a file isn't valid. Problems with the
    /// config are reported before its known violations are read.
    pub fn load_from(
        path: impl AsRef<Path>,
        workspace: &Workspace,
    ) -> Result<Self, LoadConfigError> {
        let path = path.as_ref();
        let config = read(path)?;
        let known_violations = read_optional(&Self::known_violations_path(path))?;
        Self::from_sources(
            path,
            &config,
            known_violations.as_deref(),
            workspace.graph().packages(),
        )
    }

    /// Validates the text of a config's files against `packages`, a workspace's packages, as
    /// described on [`load_from`](Self::load_from). `path` is the config file's, to say which file
    /// has a problem.
    pub(crate) fn from_sources(
        path: &Path,
        config: &str,
        known_violations: Option<&str>,
        packages: &[Package],
    ) -> Result<Self, LoadConfigError> {
        let mut parsed =
            Self::parse_for(config, packages).map_err(|errors| LoadConfigError::Invalid {
                path: path.to_owned(),
                errors,
            })?;
        if let Some(known_violations) = known_violations {
            parsed
                .add_known_violations(known_violations, packages)
                .map_err(|errors| LoadConfigError::Invalid {
                    path: Self::known_violations_path(path),
                    errors,
                })?;
        }
        Ok(parsed)
    }

    /// Adds the known violations in `source`, the text of a known violations file, to their
    /// rules.
    ///
    /// # Errors
    ///
    /// If the file isn't valid TOML or doesn't have the structure of a known violations file,
    /// returns that one error. Otherwise returns every problem found, in the order of the entries.
    fn add_known_violations(
        &mut self,
        source: &str,
        packages: &[Package],
    ) -> Result<(), ConfigErrors> {
        let KnownViolationsDef { violation } = toml::from_str(source)
            .map_err(|error| ConfigErrors::new(source, vec![PlacedError::from(error)]))?;
        let mut errors = Vec::new();
        for def in violation {
            let Some(rule) = self
                .rules
                .iter_mut()
                .find(|rule| rule.name == *def.get_ref().rule.get_ref())
            else {
                let KnownViolationDef { rule, from, to, .. } = def.into_inner();
                let span = rule.span();
                errors.push(
                    ConfigError::KnownViolationUnknownRule {
                        rule: rule.into_inner(),
                        from: from.into_inner(),
                        to: to.into_inner(),
                    }
                    .at(span),
                );
                continue;
            };
            if let Err(mut entry_errors) = rule.add_known_violation(def, packages) {
                errors.append(&mut entry_errors);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigErrors::new(source, errors))
        }
    }

    /// Parses a config and validates it against `workspace`.
    ///
    /// # Errors
    ///
    /// If the config isn't valid TOML or doesn't have the structure of a config, returns that one
    /// error. Otherwise returns every problem found: errors in named groups first, ordered by
    /// group name, then errors in rules, in the order the rules are written.
    pub fn parse(source: &str, workspace: &Workspace) -> Result<Self, ConfigErrors> {
        Self::parse_for(source, workspace.graph().packages())
    }

    /// Returns the config's rules, in the order they're written.
    #[cfg(test)]
    pub(crate) fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Parses a config and validates it against `packages`, a workspace's packages, as
    /// [`parse`](Self::parse) does.
    pub(crate) fn parse_for(source: &str, packages: &[Package]) -> Result<Self, ConfigErrors> {
        let ConfigDef { groups, forbid } = toml::from_str(source)
            .map_err(|error| ConfigErrors::new(source, vec![PlacedError::from(error)]))?;

        let members: Vec<&Package> = packages
            .iter()
            .filter(|package| package.workspace_member)
            .collect();
        let referred = referred_groups(&groups, &forbid);
        let (mut groups, mut errors) = Groups::new(groups);
        errors.extend(groups.check_members(&members));
        // Stable, so each group's own errors stay in order.
        errors.sort_by(|a, b| a.error.group().cmp(&b.error.group()));

        let mut rules = Vec::new();
        let mut first_uses = BTreeMap::new();
        for def in forbid {
            rules.extend(Rule::new(
                def,
                &groups,
                &members,
                packages,
                &mut first_uses,
                &mut errors,
            ));
        }
        if !errors.is_empty() {
            return Err(ConfigErrors::new(source, errors));
        }

        let warnings = warnings(&groups, &rules, &referred);
        Ok(Self { rules, warnings })
    }

    /// Returns how many rules the config has.
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Things in the config that are probably mistakes.
    pub fn warnings(&self) -> &[ConfigWarning] {
        &self.warnings
    }

    /// Checks every rule against `workspace`, which should be the workspace the config was
    /// validated against.
    ///
    /// Each rule is checked from each of its source packages in turn, with all of the source's own
    /// features on, as described on [`Workspace`].
    pub fn check(&self, workspace: &Workspace) -> Report {
        let analysis = analysis::analyse(&self.rules, workspace);
        Report::new(&self.rules, &analysis, self.warnings.clone())
    }
}

/// Returns where a workspace's config may be, in the order they're looked at.
pub(crate) fn config_candidates(root: &Path) -> [PathBuf; 2] {
    [
        root.join(CONFIG_FILE),
        root.join(CONFIG_DIR).join(CONFIG_FILE),
    ]
}

/// Chooses the config to use, out of the [candidates](config_candidates) `found` to exist.
///
/// # Errors
///
/// If none was found, or more than one, so it isn't clear which is meant.
pub(crate) fn choose_config(root: &Path, found: &[PathBuf]) -> Result<PathBuf, LoadConfigError> {
    match found {
        [] => Err(LoadConfigError::Missing {
            root: root.to_owned(),
        }),
        [path] => Ok(path.clone()),
        _ => Err(LoadConfigError::InBothPlaces {
            root: root.to_owned(),
        }),
    }
}

/// Returns whether there's a file at `path`.
fn exists(path: &Path) -> Result<bool, LoadConfigError> {
    path.try_exists().map_err(|error| LoadConfigError::Read {
        path: path.to_owned(),
        error,
    })
}

/// Reads the text of the file at `path`, returning `None` if there's no file there.
fn read_optional(path: &Path) -> Result<Option<String>, LoadConfigError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(LoadConfigError::Read {
            path: path.to_owned(),
            error,
        }),
    }
}

/// Reads the text of the file at `path`.
fn read(path: &Path) -> Result<String, LoadConfigError> {
    fs::read_to_string(path).map_err(|error| LoadConfigError::Read {
        path: path.to_owned(),
        error,
    })
}

/// Finds the names of the groups referred to by a rule or by another group.
fn referred_groups(
    groups: &BTreeMap<Spanned<String>, GroupDef>,
    rules: &[RuleDef],
) -> BTreeSet<String> {
    let rule_references = rules.iter().flat_map(RuleDef::selectors);
    groups
        .values()
        .chain(rule_references)
        .flat_map(GroupDef::references)
        .cloned()
        .collect()
}

/// Finds the warnings about a config: a group no rule or group refers to, and a config without
/// rules. An unused group's warning covers the groups it refers to.
fn warnings(groups: &Groups, rules: &[Rule], referred: &BTreeSet<String>) -> Vec<ConfigWarning> {
    let mut warnings: Vec<ConfigWarning> = groups
        .names()
        .filter(|name| !referred.contains(*name))
        .map(|name| ConfigWarning::UnusedGroup {
            group: name.to_owned(),
        })
        .collect();
    if rules.is_empty() {
        warnings.push(ConfigWarning::NoRules);
    }
    warnings
}
