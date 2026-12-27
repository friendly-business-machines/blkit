//! Explicit, single-service smoke check. Normal test runs never call main.
use blkit_core::inference::worker::{self, Reason, Request};
use serde::Deserialize;
use std::{ffi::OsString, path::Path, process::ExitCode, time::Duration};

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Verified,
    Failed,
    Unverified,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    result: String,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (message, code) = match verify(&args).await {
        Outcome::Verified => ("verified", 0),
        Outcome::Failed => ("failed", 1),
        Outcome::Unverified => ("unverified", 2),
    };
    println!("{message}");
    ExitCode::from(code)
}

fn selected(args: &[OsString]) -> Option<std::sync::Arc<dyn worker::Adapter>> {
    let [opt_in, backend, flag, file] = args else {
        return None;
    };
    let backend = backend.to_str()?;
    if opt_in != "--live"
        || flag != "--env-file"
        || !matches!(
            backend,
            "openai" | "anthropic" | "gemini" | "xai" | "azure_openai" | "bedrock"
        )
    {
        return None;
    }
    worker::isolated(backend, Path::new(file)).ok()
}

fn probe_timeout(backend: &str) -> Duration {
    // The first Bedrock request can include schema compilation.
    Duration::from_secs(if backend == "bedrock" { 120 } else { 20 })
}

async fn verify(args: &[OsString]) -> Outcome {
    let Some(service) = selected(args) else {
        return Outcome::Unverified;
    };
    let input = Request {
        peer: ["verification", "1", "probe"],
        prompt: "Return the word ok as the result.",
        values: serde_json::json!({}),
        files: vec![],
        schema: r#"{"type":"object","properties":{"result":{"type":"string"}},"additionalProperties":false,"required":["result"]}"#,
        max_tokens: 64,
    };
    let Ok(reply) = tokio::time::timeout(
        probe_timeout(&service.binding().backend),
        service.send(input),
    )
    .await
    else {
        return Outcome::Failed;
    };
    if reply.reason == Some(Reason::Authentication) {
        return Outcome::Unverified;
    }
    if reply.reason.is_none()
        && reply.body.trim_ascii_start().starts_with(b"{")
        && serde_json::from_slice::<Answer>(&reply.body).is_ok_and(|a| a.result == "ok")
    {
        Outcome::Verified
    } else {
        Outcome::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };
    #[test]
    fn cloud_selection_reads_only_the_requested_files_without_dispatch() {
        let docs = include_str!("../../../docs/users/enterprise.md");
        let examples = docs
            .split("```dotenv\n")
            .skip(1)
            .map(|s| s.split_once("```").unwrap().0)
            .collect::<Vec<_>>();
        let config = tempfile::NamedTempFile::new().unwrap();
        let token = tempfile::NamedTempFile::new().unwrap();
        let args = |backend: &str| {
            [
                OsString::from("--live"),
                backend.into(),
                "--env-file".into(),
                config.path().into(),
            ]
        };
        for (index, backend, other, path, secret) in [
            (
                0,
                "azure_openai",
                "bedrock",
                "/run/secrets/triage-azure",
                "synthetic-key",
            ),
            (
                1,
                "bedrock",
                "azure_openai",
                "/run/secrets/triage-bedrock.json",
                r#"{"access_key_id":"EXAMPLEACCESSKEY0000","secret_access_key":"synthetic-secret"}"#,
            ),
        ] {
            let input = examples[index]
                .replace("_TRIAGE_", "_VERIFY_")
                .replace(path, token.path().to_str().unwrap());
            std::fs::write(
                config.path(),
                format!("{input}\nAWS_PROFILE=unused\nBLKIT_AI_UNUSED_KEY_FILE=unreadable\n"),
            )
            .unwrap();
            std::fs::write(token.path(), "").unwrap();
            assert!(selected(&args(backend)).is_none());
            std::fs::write(token.path(), secret).unwrap();
            assert!(selected(&args(backend)[1..]).is_none());
            assert!(selected(&args(other)).is_none());
            let binding = selected(&args(backend)).unwrap().binding();
            assert_eq!(binding.backend, backend);
            assert_eq!(
                probe_timeout(&binding.backend).as_secs(),
                if backend == "bedrock" { 120 } else { 20 }
            );
        }
    }

    #[tokio::test]
    async fn requires_one_explicit_match_and_never_retries() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().as_os_str().to_owned();
        let settings = format!(
            "BLKIT_AI_ALLOWED_ORIGINS={base}\nBLKIT_AI_VERIFY_BACKEND=openai\nBLKIT_AI_VERIFY_MODEL=synthetic\nBLKIT_AI_VERIFY_ORIGIN={base}\nBLKIT_AI_VERIFY_AUTH=none\nBLKIT_AI_OTHER_KEY_FILE=unused-sentinel\n"
        );
        let args = |p: &str| vec!["--live".into(), p.into(), "--env-file".into(), path.clone()];
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let mut invalid = args("openai");
            invalid[1] = OsString::from_vec(vec![0xff]);
            assert_eq!(verify(&invalid).await, Outcome::Unverified);
        }
        assert_eq!(verify(&args("openai")).await, Outcome::Unverified);
        std::fs::write(&path, &settings).unwrap();
        let mut no = args("openai");
        no.remove(0);
        let mut extra = args("openai");
        extra.push("xai".into());
        for disabled in [
            vec![],
            no,
            extra,
            args("unknown"),
            args("xai"),
            args("anthropic"),
            args("gemini"),
        ] {
            assert_eq!(verify(&disabled).await, Outcome::Unverified);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
        for (code, inner, outcome) in [
            (200, r#"{"result":"ok"}"#, Outcome::Verified),
            (200, r#"["ok"]"#, Outcome::Failed),
            (200, r#"{"result":"no","result":"ok"}"#, Outcome::Failed),
            (503, "", Outcome::Failed),
            (401, "", Outcome::Unverified),
        ] {
            let handle = async {
                let mut reader = BufReader::new(listener.accept().await.unwrap().0);
                let mut header = String::new();
                while !header.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut header).await.unwrap() > 0)
                }
                assert!(!header.contains("authorization"));
                let len = header
                    .lines()
                    .find_map(|s| s.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut data = vec![0; len];
                reader.read_exact(&mut data).await.unwrap();
                let body: serde_json::Value = serde_json::from_slice(&data).unwrap();
                assert_eq!(body["max_output_tokens"], 64);
                assert_eq!(body["input"][0]["content"][0]["text"], "{}");
                let answer = serde_json::json!({"object":"response","status":"completed","output":[{"type":"message","status":"completed","role":"assistant","content":[{"type":"output_text","text":inner}]}]}).to_string();
                reader.get_mut().write_all(format!("HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",answer.len()).as_bytes()).await.unwrap();
            };
            let command = args("openai");
            let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(verify(&command), handle)
            })
            .await
            .unwrap();
            assert_eq!(result, outcome);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
    }
}
