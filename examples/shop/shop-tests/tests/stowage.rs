//! Checks the workspace's dependency rules, in `stowage.toml` at its root.

#[test]
fn stowage_rules() {
    stowage_rules::assert_workspace();
}
