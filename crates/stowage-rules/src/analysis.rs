//! Analysing a workspace against a config's rules: which dependencies break a rule, and why each
//! target is built.

pub(crate) mod check;
pub(crate) mod explain;
