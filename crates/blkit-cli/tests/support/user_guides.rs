//! Run the projects printed in the user guide using the CLI and loopback HTTP.
use super::{Child, Fixture, cargo_build, project, test_cargo};
use serde_json::Value;
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn block<'a>(page: &'a str, language: &str) -> &'a str {
    page.split_once(&format!("```{language}\n"))
        .unwrap_or_else(|| panic!("missing {language} block"))
        .1
        .split_once("\n```")
        .unwrap()
        .0
}

struct Server {
    _child: Child,
    port: u16,
}

fn wait_for(mut probe: impl FnMut() -> Option<Value>, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(result) = probe() {
            return result;
        }
        assert!(
            Instant::now() < deadline,
            "instance did not reach expected state"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

impl Server {
    fn start(root: &Fixture, name: &str) -> Self {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = Child(
            Command::new(test_cargo::target().join(format!("debug/{name}-api-worker")))
                .current_dir(root)
                .args(["local.db", "4", &format!("127.0.0.1:{port}")])
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        wait_for(
            || {
                TcpStream::connect(("127.0.0.1", port))
                    .ok()
                    .map(|_| Value::Null)
            },
            Duration::from_secs(10),
        );
        Self {
            _child: child,
            port,
        }
    }

    fn request(&self, path: &str, body: Option<&Value>, status: u16) -> Value {
        let method = if body.is_some() { "POST" } else { "GET" };
        super::http_request(
            self.port,
            method,
            path,
            &body.map(Value::to_string).unwrap_or_default(),
            status,
        )
    }

    fn poll(&self, path: &str, status: &str, count: usize) -> Value {
        wait_for(
            || {
                let item = self.request(path, None, 200);
                assert!(
                    !matches!(
                        item["status"].as_str(),
                        Some("failed" | "business-error" | "cancelled")
                    ),
                    "{item}"
                );
                (item["status"] == status
                    && item["requests"].as_array().map_or(0, Vec::len) == count)
                    .then_some(item)
            },
            Duration::from_secs(10),
        )
    }
}

fn run_cases(root: &Fixture, name: &str, cases: &[Value]) {
    let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
        .current_dir(root)
        .arg("transpile")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    cargo_build(root).unwrap();
    assert!(!cases.is_empty());
    let mut server = Server::start(root, name);
    let url = "/processes/guide/1/run/instances";
    assert!(super::http_request(server.port, "POST", url, "{", 400)["error"].is_string());
    for case in cases {
        eprintln!("{name} {case}");
        let status = if case["invalid"] == true { 400 } else { 202 };
        let start = server.request(url, Some(&case["input"]), status);
        if status == 400 {
            continue;
        }
        let path = format!("/instances/{}", start["id"].as_str().unwrap());
        for step in case["replies"].as_array().into_iter().flatten() {
            let count = step["pending"].as_u64().unwrap_or(1) as usize;
            let item = server.poll(&path, "waiting-for-input", count);
            let request = item["requests"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["prompt"] == step["prompt"])
                .unwrap_or_else(|| panic!("{item}"));
            let reply = format!(
                "{path}/requests/{}/response",
                request["id"].as_str().unwrap()
            );
            if step["restart"] == true {
                drop(server);
                server = Server::start(root, name);
                assert_eq!(
                    server.poll(&path, "waiting-for-input", count)["requests"],
                    item["requests"]
                );
            }
            let code = if step["invalid"] == true { 400 } else { 202 };
            server.request(&reply, Some(&step["body"]), code);
        }
        let item = server.poll(&path, "completed", 0);
        compare_result(&item, case);
    }
}

fn guide(path: &str) {
    let page = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/users")
            .join(path),
    )
    .unwrap();
    let source = block(&page, "bl");
    let manifest = block(&page, "toml");
    let cases: Value = serde_json::from_str(block(&page, "json")).unwrap();
    let edit = &cases["exercise"];
    let changed = source.replacen(
        edit["from"].as_str().unwrap(),
        edit["to"].as_str().unwrap(),
        1,
    );
    assert_ne!(source, changed);
    let name = format!(
        "guide_{}_{}",
        std::process::id(),
        super::NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let original = manifest
        .lines()
        .find(|line| line.starts_with("name = "))
        .unwrap();
    let root = project(
        &manifest.replace(original, &format!("name = {name:?}")),
        &[("main.bl", source)],
    );
    run_cases(&root, &name, cases["cases"].as_array().unwrap());
    fs::write(root.join("main.bl"), changed).unwrap();
    if path == "examples/tax.md" {
        run_cases(&root, &name, &[edit.clone(), cases["cases"][0].clone()]);
    } else {
        run_cases(&root, &name, std::slice::from_ref(edit));
    }
}

#[test]
fn quickstart() {
    guide("start.md");
}

#[test]
#[should_panic(expected = "missing bl block")]
fn missing_source() {
    block("no program", "bl");
}

#[test]
#[should_panic(expected = "instance did not reach")]
fn stalled_instance() {
    wait_for(|| None, Duration::ZERO);
}

fn compare_result(item: &Value, case: &Value) {
    assert_eq!(
        item.get("result").unwrap(),
        case.get("result").unwrap(),
        "unexpected result for {case}"
    );
}

#[test]
#[should_panic(expected = "unexpected result")]
fn wrong_result() {
    compare_result(
        &serde_json::json!({"result":true}),
        &serde_json::json!({"result":false}),
    );
}

macro_rules! examples {
    ($($name:ident),*) => {$(
        #[test]
        fn $name() {guide(concat!("examples/", stringify!($name), ".md"));}
    )*}
}

examples!(
    admission,
    shipping,
    subscription,
    invoice,
    onboarding,
    claim,
    discount,
    returns,
    fulfillment,
    expense,
    tax
);

#[cfg(unix)]
#[test]
fn offline_inference() {
    use std::os::unix::fs::PermissionsExt;
    let page = include_str!("../../../../docs/users/ai.md");
    let mut files = Vec::new();
    for name in [
        "support.bl",
        "support.mock.bl",
        "support.test.bl",
        "review.bl",
        "review.mock.bl",
        "review.test.bl",
    ] {
        let section = page.split_once(&format!("### {name}\n")).unwrap().1;
        files.push((name, block(section, "bl")));
    }
    let commands = page.split_once("printf '%s' ").unwrap().1;
    for line in commands.lines().take(2) {
        let (value, name) = line
            .trim_start_matches("printf '%s' ")
            .split_once(" > ")
            .unwrap();
        files.push((name, value.trim_matches('\'')));
    }
    let root = project(block(page, "toml"), &files);
    let mock = Fixture::new("blkit_mock");
    blkit_transpiler::project::Project::load(&root)
        .unwrap()
        .write_mock_runner(&mock)
        .unwrap();
    let tree = test_cargo::command()
        .args([
            "tree",
            "--offline",
            "--edges",
            "features",
            "--manifest-path",
        ])
        .arg(mock.build_manifest())
        .output()
        .unwrap();
    assert!(
        tree.status.success(),
        "{}",
        String::from_utf8_lossy(&tree.stderr)
    );
    let deps = String::from_utf8(tree.stdout).unwrap();
    assert!(
        deps.contains("mock-inference")
            && !deps.contains("aws-sigv4")
            && !deps.contains("aws-credential-types")
    );
    drop(mock);
    let wrapper = root.join("cargo-wrapper");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
exec "$PYTHON" "$DRIVER" --nested "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let cargo = test_cargo::command();
    let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
        .arg("test")
        .arg(&root)
        .env("CARGO", wrapper)
        .env("PYTHON", cargo.get_program())
        .env("DRIVER", cargo.get_args().next().unwrap())
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TARGET_DIR", test_cargo::target())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{out} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out.contains("6 passed, 0 failed, 6 selected"), "{out}");
}
