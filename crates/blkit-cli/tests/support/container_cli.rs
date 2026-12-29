use std::process::Command;

pub fn command() -> Command {
    Command::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/test-container.sh"
    ))
}
