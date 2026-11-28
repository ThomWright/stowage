//! Checks Stowage's own dependency rules, in `stowage.toml` at the workspace root.

#[test]
fn stowage_rules() {
    stowage_rules::assert_workspace();
}
