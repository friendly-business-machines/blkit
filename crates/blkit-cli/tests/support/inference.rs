use super::{
    Child, MANIFEST, cargo_build, http_request, https_provider::Provider, isolated_role_project,
    test_cargo,
};
use blkit_transpiler::project::Project;
use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    time::Duration,
};
use tokio::time::{sleep, timeout};

const KEY: &str = "sentinel-provider-credential";
const DATA: &str = "private-message";
const SOURCE: &str = r#"
namespace support;
version "1";
ai_service triage {}
start_event opened { output message: String; }
ai_task classify {
  service triage;
  input message: String;
  prompt "Classify into one topic.";
  output topic: String;
}
end_event labelled { input label: String; }
process route_message {
  flow opened -> classify;
  bind opened.message -> classify.message;
  flow classify -> labelled;
  bind classify.topic -> labelled.label;
}
subprocess child { process route_message; input message: String; output label: String; }
process parent {
  flow opened -> child;
  bind opened.message -> child.message;
  flow child -> labelled;
  bind child.label -> labelled.label;
}
"#;

#[tokio::test]
async fn generated_inference_rebinds_one_binary_and_resumes_committed_values() {
    let (root, name) = isolated_role_project(
        &MANIFEST.replace(
            "build_target = \"crate\"",
            "build_target = \"api-worker\"\npersistence = \"local\"",
        ),
        &[("classify.bl", SOURCE), ("token", KEY)],
    );
    Project::load(&root).unwrap().transpile().unwrap();
    cargo_build(&root).unwrap();
    let exe = test_cargo::target().join(format!("debug/{name}-api-worker"));
    let ca = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../blkit-core/tests/fixtures/postgres-tls/ca.pem");
    let mut previous = None::<String>;
    for (protocol, path, body) in [
        (
            "responses",
            "/v1/responses",
            r#"{"object":"response","status":"completed","output":[{"role":"assistant","status":"completed","type":"message","content":[{"type":"output_text","text":"{\"result\":\"billing\"}"}]}]}"#,
        ),
        (
            "chat-completions",
            "/v1/chat/completions",
            r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"{\"result\":\"billing\"}"}}]}"#,
        ),
    ] {
        let mut server = Provider::start().await;
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let bind = format!("127.0.0.1:{port}");
        let key = format!("{KEY}-{protocol}");
        fs::write(root.join("token"), &key).unwrap();
        fs::write(root.join("worker.env"),format!("BLKIT_AI_ALLOWED_ORIGINS={0}\nBLKIT_AI_TRIAGE_BACKEND=openai\nBLKIT_AI_TRIAGE_AUTH=bearer\nBLKIT_AI_TRIAGE_KEY_ORIGIN={0}\nBLKIT_AI_TRIAGE_KEY_FILE=token\nBLKIT_AI_TRIAGE_MODEL=synthetic\nBLKIT_AI_TRIAGE_ORIGIN={0}\n",server.origin)).unwrap();
        let log = fs::File::create(root.join("worker.log")).unwrap();
        let mut child = Child(
            Command::new(&exe)
                .current_dir(&root)
                .env_clear()
                .env("SSL_CERT_FILE", &ca)
                .env("BLKIT_AI_TRIAGE_PROTOCOL", protocol)
                .args(["--env-file", "worker.env", "local.db", "1", &bind])
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        );
        timeout(Duration::from_secs(15), async {
            while TcpStream::connect(&bind).is_err() {
                assert!(child.0.try_wait().unwrap().is_none());
                sleep(Duration::from_millis(20)).await
            }
        })
        .await
        .unwrap();
        if let Some(ref previous) = previous {
            assert_eq!(
                http_request(port, "GET", previous, "", 200)["result"],
                "billing"
            );
        }
        let reply = http_request(
            port,
            "POST",
            "/processes/support/1/parent/instances",
            &format!(r#"{{"message":"{DATA}"}}"#),
            202,
        );
        let uri = format!("/instances/{}", reply["id"].as_str().unwrap());
        let event = server.next().await;
        assert!(event.request.starts_with(&format!("POST {path} HTTP")));
        assert!(event.request.contains(DATA));
        assert!(
            event
                .request
                .contains(&format!("authorization: Bearer {key}"))
        );
        event.json(200, body).await;
        timeout(Duration::from_secs(15), async {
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
        previous = Some(uri);
        drop(child);
        assert_eq!(server.count(), 1);
        let log = fs::read_to_string(root.join("worker.log")).unwrap();
        assert!(!log.contains(KEY) && !log.contains(DATA) && !log.contains(&server.origin));
    }
}

#[path = "enterprise.rs"]
pub(super) mod enterprise;
