//! Catch backend feature leakage and loss of generated local initialization/reopen behavior.
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

#[path = "../../../tools/test-support/fixture.rs"]
mod fixture;
#[path = "../../../tools/test-support/cargo.rs"]
mod test_cargo;
use fixture::Fixture;

use blkit_transpiler::project::Project;
use serde_json::{Value, json};

fn cargo(manifest: &Path, args: &[&str], label: &str) -> String {
    let output = test_cargo::command()
        .args(args)
        .arg("--offline")
        .arg("--manifest-path")
        .arg(manifest)
        .output()
        .unwrap();
    let log = std::env::temp_dir().join(format!(
        "blkit-local-boundaries-{}-{label}.log",
        std::process::id()
    ));
    if !output.status.success() {
        fs::write(&log, [&output.stdout[..], &output.stderr[..]].concat()).unwrap();
        panic!("cargo {args:?}: {}", log.display());
    }
    String::from_utf8(output.stdout).unwrap()
}

fn has_package(tree: &str, name: &str) -> bool {
    tree.lines()
        .any(|line| line.split_whitespace().next() == Some(name))
}

#[test]
fn core_backend_features_are_independent_and_additive() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../blkit-core/Cargo.toml");
    for (label, features, local, remote) in [
        ("default", "", false, false),
        ("none", "", false, false),
        ("local", "local-persistence", true, false),
        ("remote", "remote-persistence", false, true),
        ("both", "local-persistence,remote-persistence", true, true),
    ] {
        let mut args = vec!["build", "--lib"];
        if label != "default" {
            args.push("--no-default-features");
        }
        if !features.is_empty() {
            args.extend(["--features", features]);
        }
        cargo(&manifest, &args, &format!("core-{label}-build"));
        let mut args = vec!["tree", "--edges", "normal", "--prefix", "none"];
        if label != "default" {
            args.push("--no-default-features");
        }
        if !features.is_empty() {
            args.extend(["--features", features]);
        }
        let tree = cargo(&manifest, &args, &format!("core-{label}-tree"));
        assert_eq!(has_package(&tree, "turso"), local, "{label}");
        for package in [
            "deadpool-postgres",
            "tokio-postgres",
            "tokio-postgres-rustls",
            "rustls-native-certs",
            "dotenv-ng",
        ] {
            assert_eq!(has_package(&tree, package), remote, "{label}: {package}");
        }
        for package in [
            "blkit-cli",
            "blkit-transpiler",
            "axum",
            "object_store",
            "opentelemetry-otlp",
        ] {
            assert!(!has_package(&tree, package), "{label}: {package}");
        }
        if !remote {
            assert!(!has_package(&tree, "rustls"), "{label}");
        }
    }
}

struct GeneratedLocal {
    root: Fixture,
    name: String,
}

impl GeneratedLocal {
    fn new(target: &str) -> Self {
        let root = Fixture::new(&format!("local_{}", target.replace('-', "_")));
        let name = root.file_name().unwrap().to_str().unwrap().to_owned();
        let generated = Self { root, name };
        fs::write(
            generated.root.join("blkit.toml"),
            format!(
                "[project]\nname = {:?}\nblkit = \"0.1.0\"\nbuild_target = {target:?}\n{}",
                generated.name,
                if target == "api-worker" {
                    "persistence = \"local\"\n"
                } else {
                    ""
                },
            ),
        )
        .unwrap();
        fs::write(generated.root.join("route.bl"), "namespace orders; version \"1\"; start_event start { output input: Number; } end_event done { input result: Number; } process route { flow start -> done; bind start.input -> done.result; }").unwrap();
        Project::load(&generated.root).unwrap().transpile().unwrap();
        generated
    }

    fn build(&self, local: bool) -> PathBuf {
        let manifest = self.root.build_manifest();
        cargo(&manifest, &["build"], &format!("{}-build", self.name));
        let tree = cargo(
            &manifest,
            &["tree", "--edges", "normal", "--prefix", "none"],
            &format!("{}-tree", self.name),
        );
        for package in [
            "blkit-cli",
            "blkit-transpiler",
            "chumsky",
            "logos",
            "deadpool-postgres",
            "tokio-postgres",
            "tokio-postgres-rustls",
            "rustls-native-certs",
            "dotenv-ng",
        ] {
            assert!(!has_package(&tree, package), "{}: {package}", self.name);
        }
        assert_eq!(has_package(&tree, "turso"), local);
        assert_eq!(has_package(&tree, "axum"), local);
        if !local {
            assert!(!has_package(&tree, "rustls"));
            assert!(!has_package(&tree, "object_store"));
        }
        test_cargo::target().join("debug")
    }
}

struct Process(Child);

impl Process {
    fn start(project: &GeneratedLocal, binary: &Path, bind: &str, phase: &str) -> Self {
        fs::create_dir_all(project.root.join("logs")).unwrap();
        let log = project.root.join(format!("logs/{phase}.log"));
        let output = fs::File::create(&log).unwrap();
        let process = Self(
            Command::new(binary)
                .current_dir(&project.root)
                .env_clear()
                .env("TOKIO_WORKER_THREADS", "2")
                .env("BLKIT_API_DB_POOL_MAX", "bad")
                .env("BLKIT_WORKER_DB_POOL_MAX", "0")
                .env("BLKIT_POSTGRES_INSECURE_DEV", "invalid")
                .env("BLKIT_POSTGRES_CA_FILE", "missing-ca.pem")
                .env("BLKIT_ADMIN_DATABASE_URL", "invalid-unused-admin")
                .env("BLKIT_API_DATABASE_URL", "invalid-unused-api")
                .env("BLKIT_WORKER_DATABASE_URL_FILE", "missing-unused-worker")
                .arg(project.root.join("local.db"))
                .args(["2", bind])
                .stdout(Stdio::from(output.try_clone().unwrap()))
                .stderr(Stdio::from(output))
                .spawn()
                .unwrap(),
        );
        println!("local {phase}: {}", log.display());
        process
    }

    fn wait_ready(&mut self, bind: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                self.0.try_wait().unwrap().is_none(),
                "local process exited before serving"
            );
            if TcpStream::connect(bind).is_ok() {
                return;
            }
            assert!(Instant::now() < deadline, "local startup deadline");
            sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(bind: &str, method: &str, path: &str, body: &str) -> Value {
    let mut stream = TcpStream::connect(bind).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: {bind}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (headers, body) = text.split_once("\r\n\r\n").unwrap();
    assert!(
        matches!(headers.split_whitespace().nth(1), Some("200" | "202")),
        "{text}"
    );
    serde_json::from_str(body).unwrap()
}

fn completed(bind: &str, id: &str, expected: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let row = request(bind, "GET", &format!("/instances/{id}"), "");
        if row["status"] == "completed" {
            assert_eq!(row["result"], expected);
            return row;
        }
        assert!(
            matches!(row["status"].as_str(), Some("pending" | "running")),
            "{row}"
        );
        assert!(Instant::now() < deadline, "local execution deadline: {row}");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn initialized_project_builds_and_completes_local_echo_without_postgres() {
    let root = Fixture::new("local_init_echo");
    let name = root.file_name().unwrap().to_str().unwrap().to_owned();
    let project = GeneratedLocal { root, name };
    let initialized = Command::new(env!("CARGO_BIN_EXE_blkit"))
        .current_dir(&project.root)
        .args(["init", "--no-vcs"])
        .output()
        .unwrap();
    assert!(initialized.status.success(), "{initialized:?}");
    assert!(project.root.join("blkit.toml").is_file());
    assert!(project.root.join("main.bl").is_file());
    for path in [".git", "Cargo.toml", "Cargo.lock", ".blkit", "local.db"] {
        assert!(!project.root.join(path).exists(), "unexpected {path}");
    }

    let transpiled = Command::new(env!("CARGO_BIN_EXE_blkit"))
        .current_dir(&project.root)
        .env("PATH", "")
        .arg("transpile")
        .output()
        .unwrap();
    assert!(transpiled.status.success(), "{transpiled:?}");
    assert!(project.root.join(".blkit/Cargo.toml").is_file());
    assert!(!project.root.join("local.db").exists());
    let binaries = project.build(true);
    let binary = binaries.join(format!("{}-api-worker", project.name));
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let bind = socket.local_addr().unwrap().to_string();
    drop(socket);
    let mut process = Process::start(&project, &binary, &bind, "initialized");
    process.wait_ready(&bind);
    assert!(project.root.join("local.db").is_file());
    let admitted = request(
        &bind,
        "POST",
        "/processes/example/1/echo/instances",
        r#"{"input":"42"}"#,
    );
    let row = completed(&bind, admitted["id"].as_str().unwrap(), "42");
    assert_eq!(row["input"], json!({"input": "42"}));
    println!("initialized project: local example/1/echo completed with input and result 42");
}

#[test]
fn generated_reusable_crate_builds_without_backend_or_administration_dependencies() {
    let project = GeneratedLocal::new("crate");
    let binaries = project.build(false);
    let package = project.name.clone();
    let library = binaries.join(format!("lib{package}.rlib"));
    assert!(library.exists());
    drop(project);
    assert!(!library.exists());
    test_cargo::assert_released(binaries.parent().unwrap(), &package);
}

#[test]
fn generated_local_server_and_api_worker_initialize_and_reopen_without_postgres() {
    for target in ["server", "api-worker"] {
        let project = GeneratedLocal::new(target);
        let binaries = project.build(true);
        let binary = binaries.join(format!("{}-{target}", project.name));
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = socket.local_addr().unwrap().to_string();
        drop(socket);
        let database = project.root.join("local.db");
        assert!(!database.exists());
        let mut process = Process::start(&project, &binary, &bind, "new");
        process.wait_ready(&bind);
        assert!(database.is_file());
        let admitted = request(
            &bind,
            "POST",
            "/processes/orders/1/route/instances",
            r#"{"input":"5"}"#,
        );
        let id = admitted["id"].as_str().unwrap();
        let original = completed(&bind, id, "5");
        drop(process);
        let mut process = Process::start(&project, &binary, &bind, "reopen");
        process.wait_ready(&bind);
        let reopened = completed(&bind, id, "5");
        assert_eq!(reopened["input"], original["input"]);
        assert_eq!(reopened["id"], json!(id));
        let admitted = request(
            &bind,
            "POST",
            "/processes/orders/1/route/instances",
            r#"{"input":"9"}"#,
        );
        completed(&bind, admitted["id"].as_str().unwrap(), "9");
        println!("{target}: new database completed 5; reopened retained {id} and completed 9");
        drop(process);
    }
}

#[test]
fn generated_roles_build_shipping_with_outbound_support_only_in_workers() {
    const SHIPPING: &str = include_str!("../../../examples/shipping_quote.bl");
    const SENTINEL: &str = "mock_only_sentinel_9734639";
    for (target, persistence, worker, api) in [
        ("crate", "", false, false),
        ("api-only", "", false, true),
        ("api-worker", "local", true, true),
        ("api-worker", "remote", true, true),
        ("worker-only", "", true, false),
        ("api-worker-split", "", true, false),
    ] {
        let root = Fixture::new("outbound_role");
        let name = root.file_name().unwrap().to_str().unwrap();
        let backend = if persistence.is_empty() {
            String::new()
        } else {
            format!("persistence = {persistence:?}")
        };
        fs::write(
            root.join("blkit.toml"),
            format!("[project]\nname = {name:?}\nblkit = \"0.1.0\"\nbuild_target = {target:?}\n{backend}\n"),
        ).unwrap();
        fs::write(root.join("quote.bl"), SHIPPING).unwrap();
        fs::write(root.join("carrier.mock.bl"), SENTINEL).unwrap();
        Project::load(&root).unwrap().transpile().unwrap();
        let manifest = root.build_manifest();
        let check = |manifest: &Path, worker: bool, api: bool, calls: bool| {
            let label = format!("{target}-{persistence}-{api}-{calls}");
            if calls {
                cargo(manifest, &["build"], &label);
            }
            let tree = cargo(
                manifest,
                &[
                    "tree", "--edges", "normal", "--prefix", "none", "--format", "{p} {f}",
                ],
                &label,
            );
            let core = tree
                .lines()
                .find(|line| line.starts_with("blkit-core "))
                .unwrap();
            assert_eq!(core.contains("outbound-http"), worker && calls, "{core}");
            assert!(!core.contains("mock-http"), "{core}");
            assert_eq!(has_package(&tree, "axum"), api, "{label}");
            assert_eq!(
                has_package(&tree, "turso"),
                persistence == "local",
                "{label}"
            );
            assert_eq!(
                has_package(&tree, "tokio-postgres"),
                target != "crate" && persistence != "local",
                "{label}"
            );
            if target == "crate" {
                assert!(!has_package(&tree, "reqwest"));
            }
        };
        for calls in [true, false] {
            if !calls {
                fs::write(
                    root.join("quote.bl"),
                    SHIPPING.split_once("process quote_parcel").unwrap().0,
                )
                .unwrap();
                Project::load(&root).unwrap().transpile().unwrap();
            }
            check(&manifest, worker, api, calls);
            if target == "api-worker-split" {
                check(&root.join(".blkit/api/Cargo.toml"), false, true, calls);
            }
        }
        if persistence == "local" {
            let binary = test_cargo::target()
                .join("debug")
                .join(format!("{name}-api-worker"));
            let bytes = fs::read(&binary).unwrap();
            assert!(
                !bytes
                    .windows(SENTINEL.len())
                    .any(|window| window == SENTINEL.as_bytes())
            );
            let output = Command::new(&binary)
                .current_dir(&root)
                .env_clear()
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("HTTP"));
            assert!(!root.join("blkit.db").exists());
        }
    }
}
