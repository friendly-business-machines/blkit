//! Build the development runner separately from the deployment project.
use blkit_transpiler::{CompilerError, project::Project};
use std::{
    fs::File,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub fn run_mock(directory: &Path) -> Result<(), CompilerError> {
    let project = Project::load(directory)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let scratch = builder
        .prefix("blkit_mock_")
        .rand_bytes(12)
        .tempdir()
        .map_err(|error| format!("creating temporary project: {error}"))?;
    let package = project.write_mock_runner(scratch.path())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("starting local runner: {error}"))?;
    runtime.block_on(async {
        let result = run(scratch.path(), &package).await;
        // Cargo may use a shared target. Release just this unique package after
        // the last process exits, preserving cached dependencies.
        let manifest = scratch.path().join(".blkit/Cargo.toml");
        if manifest.with_file_name("Cargo.lock").exists() {
            let status = cargo()
                .args(["clean", "--offline", "--quiet", "--manifest-path"])
                .arg(&manifest)
                .arg("--package")
                .arg(&package)
                .status()
                .await;
            if !status.is_ok_and(|status| status.success()) {
                eprintln!("warning: could not release temporary runner build artifacts");
            }
        }
        result.map_err(|error| format!("local mock runner: {error}"))
    })?;
    scratch
        .close()
        .map_err(|error| format!("removing temporary project: {error}"))?;
    Ok(())
}

fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

async fn run(root: &Path, package: &str) -> io::Result<()> {
    let messages = root.join("build.json");
    let mut build = cargo();
    build
        .args([
            "build",
            "--message-format=json-render-diagnostics",
            "--manifest-path",
        ])
        .arg(root.join(".blkit/Cargo.toml"))
        .stdout(File::create(&messages)?);
    if !wait(&mut build).await? {
        return Ok(());
    }
    let binary = executable(&messages, &format!("{package}-mock"))?;
    let mut server = Command::new(binary);
    server.env_clear().current_dir(root);
    wait(&mut server).await?;
    Ok(())
}

// Respect custom Cargo target directories and cross-compilation layouts.
fn executable(messages: &Path, name: &str) -> io::Result<PathBuf> {
    for line in BufReader::new(File::open(messages)?).lines() {
        let message: serde_json::Value = serde_json::from_str(&line?)?;
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == name
            && let Some(binary) = message["executable"].as_str()
        {
            return Ok(binary.into());
        }
    }
    Err(io::Error::other("Cargo produced no runner executable"))
}

// Return false on interruption. Reap the child before disposing of its files.
async fn wait(command: &mut Command) -> io::Result<bool> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut child = command.kill_on_drop(true).spawn()?;
    let interrupt = async {
        #[cfg(unix)]
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
        #[cfg(not(unix))]
        tokio::signal::ctrl_c().await
    };
    tokio::select! {
        result = interrupt => {
            child.kill().await?;
            result?;
            Ok(false)
        }
        status = child.wait() => {
            let status = status?;
            if !status.success() {
                return Err(io::Error::other(format!("process exited with {status}")));
            }
            Ok(true)
        }
    }
}
