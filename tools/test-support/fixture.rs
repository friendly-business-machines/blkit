//! Own one generated project until its last child and any restarts have finished.
use std::{
    cell::Cell,
    ffi::OsStr,
    ops::Deref,
    path::{Path, PathBuf},
};

use super::test_cargo;

pub struct Fixture {
    directory: tempfile::TempDir,
    built: Cell<bool>,
}

impl Fixture {
    pub fn new(prefix: &str) -> Self {
        let directory = tempfile::Builder::new()
            .prefix(&format!("{prefix}_{}_", std::process::id()))
            .tempdir_in(test_cargo::scratch())
            .unwrap();
        Self {
            directory,
            built: Cell::new(false),
        }
    }

    /// Arm cleanup before spawning Cargo, including when compilation fails.
    pub fn build_manifest(&self) -> PathBuf {
        self.built.set(true);
        self.join(".blkit/Cargo.toml")
    }
}

impl Deref for Fixture {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.directory.path()
    }
}

impl AsRef<OsStr> for Fixture {
    fn as_ref(&self) -> &OsStr {
        self.as_os_str()
    }
}

impl AsRef<Path> for Fixture {
    fn as_ref(&self) -> &Path {
        self
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.built.get() {
            test_cargo::release(&self.join(".blkit/Cargo.toml"));
        }
        // Runtime roots can contain credentials. Retain only diagnostic logs.
        if std::thread::panicking()
            && self.join("logs").is_dir()
            && let Ok(logs) = tempfile::tempdir()
            && std::fs::rename(self.join("logs"), logs.path().join("logs")).is_ok()
        {
            eprintln!("fixture diagnostics: {}", logs.keep().display());
        }
    }
}
