//! All nested test builds use the same lean profiles and live disk guard.
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// A direct Cargo run needs the same shared target as a guarded one.
pub fn target() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = workspace
        .canonicalize()
        .expect("workspace root")
        .join(std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()));
    // The default target may not exist when probing paths from an external build.
    target.canonicalize().unwrap_or(target)
}

pub fn scratch() -> PathBuf {
    let base = target().join("blkit-tmp");
    let inherited = std::env::temp_dir();
    if inherited.parent() == Some(&base)
        && inherited
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("run-")
    {
        return inherited;
    }
    let mut dir = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    dir.recursive(true).create(&base).unwrap();
    assert!(!base.is_symlink(), "refusing a symlinked scratch root");
    base
}

pub fn command() -> Command {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/cargo-test.py");
    let mut command = Command::new("python3");
    command
        .arg(script)
        .arg("--nested")
        .env("CARGO_TARGET_DIR", target());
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

/// Release a uniquely named runtime fixture after all its children have exited.
/// Call this while the generated manifest still exists.
#[allow(dead_code)]
pub fn release(manifest: &Path) {
    let result = command()
        .args(["--release-generated", "--manifest-path"])
        .arg(manifest)
        .output();
    let error = match result {
        Ok(output) if output.status.success() => return,
        Ok(output) => String::from_utf8_lossy(&output.stderr).into_owned(),
        Err(error) => error.to_string(),
    };
    let message = format!("failed to release {}: {error}", manifest.display());
    if std::thread::panicking() {
        eprintln!("{message}");
    } else {
        panic!("{message}");
    }
}

/// Check both compiled files and fingerprints without assuming Cargo's internal layout.
#[allow(dead_code)]
pub fn assert_released(target: &Path, package: &str) {
    // Another nested build can finish and clean its own files during this scan.
    fn present<T>(result: std::io::Result<T>) -> Option<T> {
        match result {
            Ok(item) => Some(item),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("inspecting Cargo artifacts: {error}"),
        }
    }

    let crate_name = package.replace('-', "_");
    let library = format!("lib{crate_name}");
    let matches = |part: &std::ffi::OsStr| {
        let name = part.to_string_lossy();
        let stem = name.split('.').next().unwrap();
        let owner = match stem.rsplit_once('-') {
            Some((owner, hash))
                if hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                owner
            }
            _ => stem,
        };
        owner == package || owner == crate_name || owner == library
    };
    let mut pending = vec![target.join("debug")];
    while let Some(directory) = pending.pop() {
        let Some(entries) = present(std::fs::read_dir(directory)) else {
            continue;
        };
        for entry in entries.filter_map(present) {
            let Some(kind) = present(entry.file_type()) else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(target).unwrap();
                assert!(
                    !relative.iter().any(matches),
                    "disposable package artifact leaked: {}",
                    relative.display()
                );
            }
        }
    }
}
