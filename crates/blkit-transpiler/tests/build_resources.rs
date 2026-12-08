use std::{path::Path, process::Command};

#[test]
fn test_builds_enforce_disk_budgets_and_release_disposable_artifacts() {
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools");
    let output = Command::new("python3")
        .args(["-m", "unittest", "discover", "-s"])
        .arg(tools)
        .args(["-p", "test_cargo_resources.py", "-v"])
        .output()
        .expect("build resource tests require Python 3 (included in the devcontainer)");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
