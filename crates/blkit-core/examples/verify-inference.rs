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

async fn verify(args: &[OsString]) -> Outcome {
    let [opt_in, backend, flag, file] = args else {
        return Outcome::Unverified;
    };
    let Some(backend) = backend.to_str() else {
        return Outcome::Unverified;
    };
    if opt_in != "--live"
        || flag != "--env-file"
        || !matches!(backend, "openai" | "anthropic" | "gemini" | "xai")
    {
        return Outcome::Unverified;
    }
    let Ok(service) = worker::isolated(backend, Path::new(file)) else {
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
    let Ok(reply) = tokio::time::timeout(Duration::from_secs(20), service.send(input)).await else {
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
