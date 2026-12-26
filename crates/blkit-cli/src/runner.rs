//! Build the development runner separately from the deployment project.
use blkit_transpiler::{
    CompilerError,
    project::Project,
    testing::{Progress, Report, TestCase},
};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

pub fn run_mock(directory: &Path) -> Result<(), CompilerError> {
    execute(directory, Mode::Mock).map(|_| ())
}

pub fn run_tests(directory: &Path, filter: Option<&str>) -> Result<bool, CompilerError> {
    execute(directory, Mode::Test(filter))
}

enum Mode<'a> {
    Mock,
    Test(Option<&'a str>),
}

fn execute(directory: &Path, mode: Mode<'_>) -> Result<bool, CompilerError> {
    let project = Project::load(directory)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let scratch = builder
        .prefix(match mode {
            Mode::Mock => "blkit_mock_",
            Mode::Test(_) => "blkit_test_",
        })
        .rand_bytes(12)
        .tempdir()
        .map_err(|error| format!("creating temporary project: {error}"))?;
    let (package, cases) = match mode {
        Mode::Mock => (project.write_mock_runner(scratch.path())?, None),
        Mode::Test(filter) => {
            let (package, cases) = project.write_test_runner(scratch.path(), filter)?;
            (package, Some(cases))
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("starting local runner: {error}"))?;
    let result = runtime.block_on(async {
        let result = run(scratch.path(), &package, cases.as_deref()).await;
        // Cargo may use a shared target. Release just this unique package after
        // the last process exits, preserving cached dependencies.
        let manifest = scratch.path().join(".blkit/Cargo.toml");
        if manifest.with_file_name("Cargo.lock").exists() {
            let status = cargo()
                .args(["clean", "--offline", "--quiet", "--manifest-path"])
                .arg(&manifest)
                .arg("--package")
                .arg(&package)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
            if !status.is_ok_and(|status| status.success()) {
                eprintln!("warning: could not release temporary runner build artifacts");
            }
        }
        result
    });
    scratch
        .close()
        .map_err(|error| format!("removing temporary project: {error}"))?;
    result.map_err(|error| format!("local runner: {error}").into())
}

fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

async fn run(root: &Path, package: &str, cases: Option<&[TestCase]>) -> io::Result<bool> {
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
    if cases.is_some() {
        build.stderr(Stdio::null());
    }
    if !matches!(
        wait(&mut build, None)
            .await
            .map_err(|e| io::Error::other(format!("runner build failed: {e}")))?,
        Exit::Success
    ) {
        return Ok(cases.is_none());
    }
    if let Some(cases) = cases {
        let binary = executable(&messages, &format!("{package}-test"))
            .map_err(|_| io::Error::other("runner build failed: missing executable"))?;
        return suite(root, &binary, cases).await;
    }
    let binary = executable(&messages, &format!("{package}-mock"))?;
    let mut server = Command::new(binary);
    server.env_clear().current_dir(root);
    wait(&mut server, None).await?;
    Ok(true)
}

async fn suite(root: &Path, binary: &Path, cases: &[TestCase]) -> io::Result<bool> {
    let mut passed = 0;
    for case in cases {
        let private = tempfile::tempdir_in(root)?;
        let path = private.path();
        fs::write(path.join("script.json"), serde_json::to_vec(&case.script)?)?;
        let mut command = Command::new(binary);
        command
            .env_clear()
            .current_dir(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let exit = wait(&mut command, Some(case.timeout)).await;
        let progress = fs::read(path.join("progress.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Progress>(&bytes).ok());
        let result = match exit {
            Ok(Exit::Interrupted) => {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"));
            }
            Ok(Exit::TimedOut) => Err(case.failure(progress.as_ref(), "case timeout")),
            Err(_) => Err(case.failure(progress.as_ref(), "runner failed")),
            Ok(Exit::Success) => fs::read(path.join("report.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Report>(&bytes).ok())
                .ok_or_else(|| case.failure(progress.as_ref(), "missing or invalid runner report"))
                .and_then(|report| case.assess(report)),
        };
        private.close()?;
        match result {
            Ok(()) => {
                println!("PASS {}", case.name);
                passed += 1;
            }
            Err(diagnostic) => {
                println!("FAIL {}", case.name);
                eprintln!("{diagnostic}");
            }
        }
    }
    let selected = cases.len();
    let failed = selected - passed;
    println!("{passed} passed, {failed} failed, {selected} selected");
    Ok(failed == 0 && selected > 0)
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

enum Exit {
    Success,
    Interrupted,
    TimedOut,
}

// Bound even a stalled engine and reap the child before disposing of its files.
async fn wait(command: &mut Command, limit: Option<Duration>) -> io::Result<Exit> {
    let launched = tokio::time::Instant::now();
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
        biased;
        _ = async {
            match limit {
                Some(duration)=>tokio::time::sleep_until(launched+duration).await,
                None=>std::future::pending().await,
            }
        } => {
            child.kill().await?;
            Ok(Exit::TimedOut)
        }
        result = interrupt => {
            child.kill().await?;
            result?;
            Ok(Exit::Interrupted)
        }
        status = child.wait() => {
            let status = status?;
            if !status.success() {
                return Err(io::Error::other(format!("process exited with {status}")));
            }
            Ok(Exit::Success)
        }
    }
}
