//! Generated applications use normal environment resolution, hostnames and
//! TLS. Only the disposable test copy of the client has loopback DNS.
use super::*;
use crate::{managed_runtime, seaweed};

const AZURE: &str = "https://sample.openai.azure.com";
const AWS: &str = "https://bedrock-runtime.us-east-1.amazonaws.com";

fn test_connector(root: &Path, name: &str, server: &Provider) {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blkit-core")
        .canonicalize()
        .unwrap();
    let package = format!("{name}_connector");
    let copy = root.join(&package);
    fn copy_sources(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dest = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_sources(&entry.path(), &dest);
            } else if entry.path().extension().is_some_and(|e| e == "rs") {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    copy_sources(&core.join("src"), &copy.join("src"));
    let source = fs::read_to_string(core.join("Cargo.toml")).unwrap();
    let deps = source
        .split_once("[dependencies]")
        .unwrap()
        .1
        .split_once("[dev-dependencies]")
        .unwrap()
        .0;
    let features = source
        .split_once("[features]")
        .unwrap()
        .1
        .split_once("[[example]]")
        .unwrap()
        .0;
    fs::write(copy.join("Cargo.toml"),format!("[package]\nname={package:?}\nversion=\"0.1.0\"\nedition=\"2024\"\n[dependencies]{deps}\n[features]{features}")).unwrap();
    let path = copy.join("src/transport.rs");
    let source = fs::read_to_string(&path).unwrap();
    let marker = "Client::builder()";
    assert_eq!(source.matches(marker).count(), 1);
    let port = server
        .origin
        .rsplit_once(':')
        .unwrap()
        .1
        .parse::<u16>()
        .unwrap();
    let client = [AZURE, AWS]
        .into_iter()
        .fold(marker.to_owned(), |client, origin| {
            let host = origin.strip_prefix("https://").unwrap();
            format!("{client}.resolve({host:?}, std::net::SocketAddr::from(([127,0,0,1],{port})))")
        });
    fs::write(path, source.replace(marker, &client)).unwrap();
    let path = root.join(".blkit/Cargo.toml");
    let manifest = fs::read_to_string(&path).unwrap();
    let old = format!("path = {core:?}");
    assert_eq!(manifest.matches(&old).count(), 1);
    fs::write(
        path,
        manifest.replace(&old, &format!("path = {copy:?}, package = {package:?}")),
    )
    .unwrap();
}

#[tokio::test]
async fn generated_combined_cloud_providers() {
    deployments(None).await;
}

pub(crate) async fn deployments(remote: Option<(&str, &str)>) {
    let target = if remote.is_some() {
        "build_target = \"api-worker-split\""
    } else {
        "build_target = \"api-worker\"\npersistence = \"local\""
    };
    let source = SOURCE
        .replace("service triage;", "service triage; timeout \"3s\";")
        .replace(
            "process route_message {",
            "error_event check_submission {}\nprocess route_message {",
        )
        .replace(
            "flow classify -> labelled;",
            "flow classify -> labelled; flow classify -> check_submission on ai_uncertain;",
        );
    let (root, name) = isolated_role_project(
        &MANIFEST.replace("build_target = \"crate\"", target),
        &[("classify.bl", &source), ("token", KEY)],
    );
    Project::load(&root).unwrap().transpile().unwrap();
    let mut server = Provider::inference().await;
    test_connector(&root, &name, &server);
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
    let ca = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blkit-core/tests/fixtures/inference-tls/ca.pem");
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
    let binary = |role: &str| test_cargo::target().join(format!("debug/{name}-{role}"));
    let doc = serde_json::json!({"access_key_id":"EXAMPLEACCESSKEY0000","secret_access_key":KEY});
    fs::write(root.join("credentials"), doc.to_string()).unwrap();
    for (index, origin) in [AZURE, AWS].into_iter().enumerate() {
        let azure = origin == AZURE;
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let bind = format!("127.0.0.1:{port}");
        let mut worker = Command::new(binary(if remote.is_some() {
            "worker"
        } else {
            "api-worker"
        }));
        worker
            .env_clear()
            .env("SSL_CERT_FILE", &ca)
            .env("BLKIT_LOG_LEVEL", "trace")
            .env("BLKIT_AI_ALLOWED_ORIGINS", origin)
            .env("BLKIT_AI_TRIAGE_ORIGIN", origin)
            .env("BLKIT_AI_UNUSED_KEY_FILE", "missing-sentinel");
        if azure {
            worker
                .env("BLKIT_AI_TRIAGE_BACKEND", "azure_openai")
                .env("BLKIT_AI_TRIAGE_MODEL", "inference-west")
                .env("BLKIT_AI_TRIAGE_AUTH", "api_key")
                .env("BLKIT_AI_TRIAGE_KEY_ORIGIN", AZURE)
                .env("BLKIT_AI_TRIAGE_KEY_FILE", "token");
        } else {
            worker
                .env("BLKIT_AI_TRIAGE_BACKEND", "bedrock")
                .env("BLKIT_AI_TRIAGE_MODEL", "anthropic.claude-example-v1:0")
                .env(
                    "BLKIT_AI_TRIAGE_ALLOWED_MODELS",
                    "anthropic.claude-example-v1:0",
                )
                .env("BLKIT_AI_TRIAGE_AUTH", "sigv4")
                .env("BLKIT_AI_TRIAGE_REGION", "us-east-1")
                .env("BLKIT_AI_TRIAGE_CREDENTIALS_FILE", "credentials");
        }
        let mut api = remote.map(|(url, endpoint)| {
            seaweed::configure(&mut worker, endpoint);
            managed_runtime::configure(&mut worker, url, &["worker"]);
            if !azure {
                let invalid = worker
                    .current_dir(&root)
                    .env("BLKIT_AI_TRIAGE_REGION", "wrong-region-sentinel")
                    .output()
                    .unwrap();
                let diagnostic = String::from_utf8(invalid.stderr).unwrap();
                assert!(!invalid.status.success());
                assert!(!diagnostic.contains("wrong-region-sentinel") && !diagnostic.contains(KEY));
                assert!(diagnostic.contains("REGION"));
                worker.env("BLKIT_AI_TRIAGE_REGION", "us-east-1");
            }
            let mut api = Command::new(binary("api"));
            api.env_clear()
                .arg(&bind)
                .env("BLKIT_AI_TRIAGE_AUTH", "invalid")
                .env("BLKIT_AI_TRIAGE_CREDENTIALS_FILE", "missing-sentinel");
            seaweed::configure(&mut api, endpoint);
            managed_runtime::configure(&mut api, url, &["api"]);
            start(api, "api")
        });
        if remote.is_none() {
            worker.args(["local.db", "1", &bind]);
        }
        let mut worker = start(worker, "worker");
        timeout(Duration::from_secs(20), async {
            loop {
                assert!(
                    worker.0.try_wait().unwrap().is_none(),
                    "worker failed during startup"
                );
                if let Some(api) = api.as_mut() {
                    assert!(api.0.try_wait().unwrap().is_none());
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
        .unwrap();
        let reply = http_request(
            port,
            "POST",
            "/processes/support/1/parent/instances",
            &format!(r#"{{"message":"{DATA}"}}"#),
            202,
        );
        let uri = format!("/instances/{}", reply["id"].as_str().unwrap());
        let event = server.next().await;
        assert!(event.request.contains(DATA));
        if azure {
            assert!(event.request.contains(&format!("api-key: {KEY}")));
            assert!(event.request.contains("inference-west"));
            event.json(200,r#"{"object":"response","status":"completed","output":[{"role":"assistant","status":"completed","type":"message","content":[{"type":"output_text","text":"{\"result\":\"billing\"}"}]}]}"#).await;
        } else {
            assert!(event.request.contains("Credential=EXAMPLEACCESSKEY0000/"));
            assert!(!event.request.contains(KEY) && !event.request.contains("Credential=admin/"));
            event.json(200,r#"{"stopReason":"end_turn","output":{"message":{"role":"assistant","content":[{"text":"{\"result\":\"billing\"}"}]}}}"#).await;
        }
        timeout(Duration::from_secs(20), async {
            loop {
                let row = http_request(port, "GET", &uri, "", 200);
                assert_ne!(row["status"], "failed", "{row}");
                if row["status"] == "completed" {
                    assert_eq!(row["result"], "billing");
                    break;
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        let reply = http_request(
            port,
            "POST",
            "/processes/support/1/route_message/instances",
            &format!(r#"{{"message":"{DATA}"}}"#),
            202,
        );
        let uri = format!("/instances/{}", reply["id"].as_str().unwrap());
        let pending = timeout(Duration::from_secs(10), server.next())
            .await
            .unwrap();
        timeout(Duration::from_secs(15), async {
            loop {
                let row = http_request(port, "GET", &uri, "", 200);
                if matches!(
                    row["status"].as_str(),
                    Some("completed" | "failed" | "business-error")
                ) {
                    assert_eq!(row["status"], "business-error");
                    assert_eq!(row["terminal_name"], "check_submission");
                    break;
                }
                sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        drop(pending);
        drop(worker);
        drop(api);
        assert_eq!(server.count(), 2 * (index + 1));
        let logs = fs::read_to_string(root.join("worker.log")).unwrap();
        assert!(!logs.contains(KEY) && !logs.contains(DATA) && !logs.contains("EXAMPLEACCESSKEY"));
    }
    drop(root);
    test_cargo::assert_released(&test_cargo::target(), &format!("{name}_connector"));
}
