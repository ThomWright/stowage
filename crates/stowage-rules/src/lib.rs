// The Markdown files link to each other by relative path, which works on GitHub but not in rustdoc.
// Markdown uses the first definition of a link, so the definitions here replace the files' own.
//! [guide]: crate::guide
//! [glossary]: crate::glossary
//!
#![doc = include_str!("../README.md")]

mod analysis;
mod assert;
mod config;
mod de;
mod diagnostic;
mod graph;
mod group;
mod report;
mod rule;
mod workspace;

pub use assert::assert_workspace;
pub use config::{Config, LoadConfigError};
pub use diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
pub use graph::PackageId;
pub use report::{DependencyViolation, PackageViolation, Report, UnusedEntry, Violation};
pub use rule::{EntryLocation, PathKind};
pub use workspace::{LoadError, Workspace};

/// [glossary]: crate::glossary
///
#[doc = include_str!("../docs/guide.md")]
pub mod guide {}

#[doc = include_str!("../docs/glossary.md")]
pub mod glossary {}
