use super::{MANIFEST, blkit::project::Project, project};
use std::{fs, process::Command};

const SHIPPING: &str = include_str!("../../../../examples/shipping_quote.bl");
const SENTINEL: &str = "INVALID_DEVELOPMENT_ONLY_957728";

#[test]
fn production_excludes_development_suffixes_only() {
    let root = project(
        MANIFEST,
        &[
            ("test.mock.bl", SENTINEL),
            ("tests/nested/scenario.test.bl", SENTINEL),
            ("tests/normal.bl", SHIPPING),
        ],
    );
    let loaded = Project::load(&root).unwrap();
    assert_eq!(loaded.sources, [root.join("tests/normal.bl")]);
    loaded.transpile().unwrap();
    for file in ["Cargo.toml", "src/lib.rs", "src/scope_0.rs"] {
        let contents = fs::read_to_string(root.join(".blkit").join(file)).unwrap();
        for excluded in [SENTINEL, "mock-http", "with_mock"] {
            assert!(!contents.contains(excluded), "found {excluded} in {file}");
        }
    }
    fs::remove_file(root.join("tests/normal.bl")).unwrap();
    assert!(Project::load(&root).unwrap_err().contains("no .bl files"));
}

#[test]
fn direct_fixture_compilation_rejects_even_valid_application_source() {
    let root = project(MANIFEST, &[]);
    for name in ["carrier.mock.bl", "shipping.test.bl"] {
        fs::write(root.join(name), SHIPPING).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
            .current_dir(&root)
            .args([name, "out.rs"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("fixture"));
        assert!(!root.join("out.rs").exists());
    }
}

#[test]
fn mock_command_requires_explicit_mode_and_reports_fixture_locations_before_build() {
    let root = project(
        &MANIFEST.replace("\"crate\"", "\"api-only\""),
        &[
            ("carrier.bl", SHIPPING),
            ("tests/error.test.bl", SENTINEL),
            (
                "tests/invalid.mock.bl",
                r#"namespace shipping;
version "1";
mock shipping_quote { when { weight: "42" } timeout; }"#,
            ),
        ],
    );
    for arguments in [
        vec!["run"],
        vec!["run", "--mock", "--live"],
        vec!["run", "--mock", "--mock"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
            .current_dir(&root)
            .args(arguments)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
    }
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_blkit"))
            .current_dir(&root)
            .env("PATH", "")
            .args(["run", "--mock"])
            .output()
            .unwrap()
    };
    let output = run();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("invalid.mock.bl") && stderr.contains("line 3"),
        "{stderr}"
    );
    assert!(!stderr.contains(SENTINEL));
    fs::remove_file(root.join("carrier.bl")).unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no executable"));
    assert!(!root.join(".blkit").exists());
}

#[test]
fn child_http_call_enables_client_only_in_worker_packages() {
    let child = format!(
        r#"{SHIPPING}
subprocess get_quote {{
    process quote_parcel;
    input postcode: String;
    input weight: Number;
    output quote: ShippingQuote;
}}
process parent {{
    flow parcel -> get_quote;
    bind parcel.postcode -> get_quote.postcode;
    bind parcel.weight -> get_quote.weight;
    flow get_quote -> quoted;
    bind get_quote.quote -> quoted.quote;
}}"#
    );
    let unused = SHIPPING.split_once("process quote_parcel").unwrap().0;
    for (target, worker) in [
        ("crate", false),
        ("api-only", false),
        ("worker", true),
        ("server", true),
        ("api-worker-split", true),
        ("worker-only", true),
        ("api-worker\"\npersistence = \"local", true),
        ("api-worker\"\npersistence = \"remote", true),
    ] {
        for (source, used) in [(child.as_str(), true), (unused, false)] {
            let root = project(&MANIFEST.replace("crate", target), &[("quote.bl", source)]);
            Project::load(&root).unwrap().transpile().unwrap();
            let manifest = fs::read_to_string(root.join(".blkit/Cargo.toml")).unwrap();
            assert_eq!(
                manifest.contains("outbound-http"),
                worker && used,
                "{target}, {used}"
            );
            assert!(!manifest.contains("mock-http"));
            if used && worker && target != "server" && !target.contains("local") {
                let path = fs::read_dir(root.join(".blkit/src/bin"))
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                let generated = fs::read_to_string(path).unwrap();
                assert_eq!(
                    generated.matches("args.env_file.as_deref()").count(),
                    1,
                    "read settings once for {target}"
                );
            }
            if target == "api-worker-split" {
                let api = fs::read_to_string(root.join(".blkit/api/Cargo.toml")).unwrap();
                assert!(!api.contains("outbound-http") && !api.contains("mock-http"));
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn interactive_shipping_mock_uses_private_storage_and_no_live_configuration() {
    use super::{Child, http_request, test_cargo};
    use std::{
        net::{TcpListener, TcpStream},
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    let guide = include_str!("../../../../docs/users/http.md");
    let block = |label: &str| {
        guide
            .split_once(label)
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0
    };
    let manifest = block("```toml\n");
    let support = include_str!("../../../../docs/users/ai.md");
    let mut ai = support
        .split("```bl\n")
        .skip(1)
        .map(|tail| tail.split_once("\n```").unwrap().0);
    let mut sources = guide
        .split("```bl\n")
        .skip(1)
        .map(|tail| tail.split_once("\n```").unwrap().0);
    assert_eq!(sources.next().unwrap(), SHIPPING.trim());
    assert!(guide.contains("```sh\nblkit run --mock\n```"));
    let root = project(
        manifest,
        &[
            ("shipping.bl", SHIPPING),
            ("support.bl", ai.next().unwrap()),
            ("support.mock.bl", ai.next().unwrap()),
            ("ignored.test.bl", SENTINEL),
            ("target/ignored.mock.bl", SENTINEL),
            ("tests/mocks/carrier.mock.bl", sources.next().unwrap()),
            (".blkit/Cargo.toml", SENTINEL),
            (".blkit/Cargo.lock", SENTINEL),
            (".blkit/src/lib.rs", SENTINEL),
            ("Cargo.lock", SENTINEL),
            ("blkit.db", SENTINEL),
        ],
    );
    let trap = TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let origin = format!("https://{}", trap.local_addr().unwrap());
    let token = root.join("unreadable-token");
    // A worker opening this FIFO for reading would never become ready.
    assert!(
        Command::new("mkfifo")
            .arg(&token)
            .status()
            .unwrap()
            .success()
    );
    let scratch = root.join("temporary");
    fs::create_dir(&scratch).unwrap();
    let log = root.join("startup.log");
    let cargo = test_cargo::command();
    let wrapper = root.join("cargo-wrapper");
    fs::write(
        &wrapper,
        "#!/bin/sh\nexec \"$PYTHON\" \"$DRIVER\" --nested \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let mut cli = Child(
        Command::new(env!("CARGO_BIN_EXE_blkit"))
            .args(["run", "--mock"])
            .arg(&root)
            .env("CARGO", wrapper)
            .env("PYTHON", cargo.get_program())
            .env("DRIVER", cargo.get_args().next().unwrap())
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_TARGET_DIR", test_cargo::target())
            .env("TMPDIR", &scratch)
            .env("BLKIT_ATTACHMENT_ROOT", root.join("production-attachments"))
            .env("BLKIT_WORKER_DATABASE_URL_FILE", &token)
            .env("BLKIT_AI_TRIAGE_BASE_URL", &origin)
            .env("BLKIT_AI_TRIAGE_API_KEY_FILE", &token)
            .env("BLKIT_HTTP_ALLOWED_ORIGINS", &origin)
            .env("BLKIT_HTTP_CARRIER_BASE_URL", &origin)
            .env("BLKIT_HTTP_CARRIER_ORIGIN", &origin)
            .env("BLKIT_HTTP_CARRIER_TOKEN_FILE", &token)
            .stdout(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(900);
    let port = loop {
        let output = fs::read_to_string(&log).unwrap();
        if let Some(port) = output
            .trim()
            .strip_prefix("Mock mode listening on http://127.0.0.1:")
        {
            break port.parse().unwrap();
        }
        assert!(
            cli.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "mock runner startup: {output}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let message = http_request(
        port,
        "POST",
        "/processes/support/1/route_message/instances",
        r#"{"message":"Please resend my receipt"}"#,
        202,
    );
    let status_path = format!("/instances/{}", message["id"].as_str().unwrap());
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = http_request(port, "GET", &status_path, "", 200);
        if state["status"] == "completed" {
            assert_eq!(state["result"], "billing");
            break;
        }
        assert!(Instant::now() < deadline, "{state}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let run = |postcode: &str| {
        let reply = http_request(
            port,
            "POST",
            "/processes/shipping/1/quote_parcel/instances",
            &format!(r#"{{"postcode":"{postcode}","weight":"4.2"}}"#),
            202,
        );
        let path = format!("/instances/{}", reply["id"].as_str().unwrap());
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let state = http_request(port, "GET", &path, "", 200);
            if matches!(
                state["status"].as_str(),
                Some("completed" | "failed" | "business-error")
            ) {
                return state;
            }
            assert!(Instant::now() < deadline, "{state}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let results = [
        run("0800"),
        run("0800"),
        run("9999"),
        run("unmatched"),
        run("3000"),
    ];
    assert!(
        Command::new("kill")
            .args(["-TERM", &cli.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = cli.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "mock command did not shut down");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    assert!(!root.join("production-attachments").exists());
    assert_eq!(
        fs::read_to_string(root.join("blkit.toml")).unwrap(),
        manifest
    );
    for path in [
        ".blkit/Cargo.toml",
        ".blkit/Cargo.lock",
        ".blkit/src/lib.rs",
        "Cargo.lock",
        "blkit.db",
    ] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), SENTINEL);
    }
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    for result in &results[..2] {
        assert_eq!(result["status"], "completed", "{result}");
        assert_eq!(
            result["result"],
            serde_json::json!({"amount":"16.00", "currency":"AUD"})
        );
    }
    assert_eq!(results[2]["status"], "business-error", "{}", results[2]);
    assert_eq!(results[2]["terminal_name"], "carrier_unavailable");
    assert_eq!(results[4]["terminal_name"], "check_with_carrier");
    assert_eq!(results[3]["status"], "failed", "{}", results[3]);
    assert!(
        results[3]["error"]
            .as_str()
            .is_some_and(|message| message.contains("mock")),
        "{}",
        results[3]
    );
}

#[tokio::test]
async fn generated_local_shipping_quote_selects_explicit_configuration() {
    live_shipping(None).await;
}

pub(super) async fn live_shipping(remote: Option<(&str, &str)>) {
    use super::{
        Child, cargo_build, http_request, https_provider::Provider, isolated_role_project,
        managed_runtime, seaweed, test_cargo,
    };
    use std::{
        net::{TcpListener, TcpStream},
        path::Path,
        time::Duration,
    };
    use tokio::time::{sleep, timeout};

    const TOKEN: &str = "private-carrier-token";
    const POSTCODE: &str = "private-postcode";
    const RESPONSE: &str = "private-provider-response";
    let target = if remote.is_some() {
        "build_target = \"api-worker-split\""
    } else {
        "build_target = \"api-worker\"\npersistence = \"local\""
    };
    let (root, name) = isolated_role_project(
        &MANIFEST.replace("build_target = \"crate\"", target),
        &[("shipping.bl", SHIPPING), ("token", TOKEN)],
    );
    Project::load(&root).unwrap().transpile().unwrap();
    cargo_build(&root).unwrap();
    if remote.is_some() {
        let output = test_cargo::command()
            .args(["build", "--offline", "--manifest-path"])
            .arg(root.join(".blkit/api/Cargo.toml"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let mut provider = Provider::start().await;
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let bind = format!("127.0.0.1:{port}");
    fs::write(root.join("carrier.env"), format!(
        "BLKIT_HTTP_ALLOWED_ORIGINS={0}\nBLKIT_HTTP_CARRIER_ORIGIN={0}\nBLKIT_HTTP_CARRIER_BASE_URL=https://ignored.invalid\nBLKIT_HTTP_CARRIER_TOKEN_FILE=token\n",
        provider.origin
    )).unwrap();
    let binary = |role: &str| test_cargo::target().join(format!("debug/{name}-{role}"));
    let start = |mut command: Command, role: &str| {
        let log = fs::File::create(root.join(format!("{role}.log"))).unwrap();
        Child(
            command
                .current_dir(&root)
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        )
    };

    let mut worker = Command::new(binary(if remote.is_some() {
        "worker"
    } else {
        "api-worker"
    }));
    let ca = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blkit-core/tests/fixtures/postgres-tls/ca.pem");
    worker
        .env_clear()
        .env("BLKIT_HTTP_CARRIER_BASE_URL", &provider.origin)
        .env("SSL_CERT_FILE", ca)
        .args(["--env-file", "carrier.env"]);
    let mut api = remote.map(|(url, endpoint)| {
        seaweed::configure(&mut worker, endpoint);
        managed_runtime::configure(&mut worker, url, &["worker"]);
        let trap = root.join("api-must-not-open");
        #[cfg(unix)]
        assert!(
            Command::new("mkfifo")
                .arg(&trap)
                .status()
                .unwrap()
                .success()
        );
        let mut api = Command::new(binary("api"));
        api.env_clear()
            .env("BLKIT_HTTP_CARRIER_TOKEN_FILE", trap)
            .arg(&bind);
        seaweed::configure(&mut api, endpoint);
        managed_runtime::configure(&mut api, url, &["api"]);
        start(api, "api")
    });
    if remote.is_none() {
        worker.args(["local.db", "2", &bind]);
    }
    let mut worker = start(worker, "worker");
    timeout(Duration::from_secs(20), async {
        loop {
            assert!(
                worker.0.try_wait().unwrap().is_none(),
                "worker exited during startup"
            );
            if let Some(api) = api.as_mut() {
                assert!(
                    api.0.try_wait().unwrap().is_none(),
                    "API exited during startup"
                );
            }
            if TcpStream::connect(&bind).is_ok()
                && (api.is_none()
                    || fs::read_to_string(root.join("worker.log"))
                        .unwrap()
                        .contains("worker ready"))
            {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("roles did not become ready");
    for (status, body, terminal) in [
        (200, r#"{"amount":"16.00","currency":"AUD"}"#, None),
        (422, RESPONSE, Some("carrier_unavailable")),
        (200, RESPONSE, Some("check_with_carrier")),
    ] {
        let reply = http_request(
            port,
            "POST",
            "/processes/shipping/1/quote_parcel/instances",
            &format!(r#"{{"postcode":"{POSTCODE}","weight":"4.2"}}"#),
            202,
        );
        let path = format!("/instances/{}", reply["id"].as_str().unwrap());
        let exchange = provider.next().await;
        let (head, payload) = exchange.request.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /quotes HTTP/1.1"));
        assert!(
            head.to_ascii_lowercase()
                .contains(&format!("authorization: bearer {TOKEN}"))
        );
        assert!(head.to_ascii_lowercase().contains("idempotency-key: "));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(payload).unwrap(),
            serde_json::json!({"destination":POSTCODE,"weight":"4.2"})
        );
        exchange.json(status, body).await;
        let row = timeout(Duration::from_secs(15), async {
            loop {
                let row = http_request(port, "GET", &path, "", 200);
                if matches!(
                    row["status"].as_str(),
                    Some("completed" | "business-error" | "failed")
                ) {
                    break row;
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        for secret in [TOKEN, RESPONSE] {
            assert!(
                !row.to_string().contains(secret),
                "private data in process status"
            );
        }
        match terminal {
            None => {
                assert_eq!(row["status"], "completed");
                assert_eq!(
                    row["result"],
                    serde_json::json!({"amount":"16.00","currency":"AUD"})
                );
            }
            Some(name) => {
                assert_eq!(row["status"], "business-error");
                assert_eq!(row["terminal_name"], name);
                assert!(row["result"].is_null());
            }
        }
    }
    assert_eq!(provider.count(), 3);
    drop(worker);
    drop(api);
    for log in ["worker.log", "api.log"] {
        if !root.join(log).exists() {
            continue;
        }
        let output = fs::read_to_string(root.join(log)).unwrap();
        for secret in [TOKEN, RESPONSE, POSTCODE, provider.origin.as_str()] {
            assert!(!output.contains(secret), "private data in {log}");
        }
    }
}
