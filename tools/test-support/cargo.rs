//! All nested test builds use the same lean profiles and live disk guard.
use std::{path::Path, process::Command};

pub fn command() -> Command {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/cargo-test.py");
    let mut command = Command::new("python3");
    command.arg(script).arg("--nested");
    command
}

/// Only for throwaway consumers whose execution finishes inside Cargo itself.
/// Never clean a runtime fixture here: its executable is still needed by callers.
#[allow(dead_code)] // Runtime-only suites use command() without disposable cleanup.
pub fn disposable() -> Command {
    let mut command = command();
    command.arg("--clean-generated");
    command
}
