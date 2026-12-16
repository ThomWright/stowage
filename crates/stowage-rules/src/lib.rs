#![doc = include_str!("../README.md")]

mod assert;
mod check;
mod config;
mod de;
mod diagnostic;
mod graph;
mod group;
mod rule;
mod workspace;

pub use assert::assert_workspace;
pub use check::{Hop, Report, UnusedException, Violation};
pub use config::{Config, LoadConfigError};
pub use diagnostic::{ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
pub use rule::{ExceptionLocation, PathKind};
pub use workspace::{LoadError, Workspace};
