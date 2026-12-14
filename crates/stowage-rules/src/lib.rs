#![doc = include_str!("../README.md")]

mod assert;
mod check;
mod config;
mod de;
mod graph;
mod group;
mod rule;

pub use assert::assert_workspace;
pub use check::{Hop, Report, UnusedException, Violation};
pub use config::{Config, ConfigError, ConfigErrors, ConfigWarning, GroupId, SchemaError};
pub use graph::{Graph, LoadError};
pub use rule::PathKind;
