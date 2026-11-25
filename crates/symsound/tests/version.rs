//! One version for the whole product: the app shows the version of the workspace.

#[test]
fn the_app_carries_the_workspace_version() {
    let project = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apple/project.yml"
    ))
    .unwrap();
    let marketing = project
        .lines()
        .find_map(|line| line.trim().strip_prefix("MARKETING_VERSION:"))
        .map(|value| value.trim().trim_matches('"'))
        .expect("MARKETING_VERSION in apple/project.yml");
    assert_eq!(
        marketing,
        env!("CARGO_PKG_VERSION"),
        "bump apple/project.yml MARKETING_VERSION together with the workspace version in Cargo.toml"
    );
}
