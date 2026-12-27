//! Synthetic identities only. Never use profile, metadata or token discovery.
use super::*;
use serde_json::json;
use tempfile::NamedTempFile;

const AZURE: &str = "https://sample.openai.azure.com";
const BEDROCK: &str = "https://bedrock-runtime.us-east-1.amazonaws.com";
const MODEL: &str = "anthropic.claude-example-v1:0";
const DEPLOYMENT: &str = "inference-west";
const ACCESS: &str = "EXAMPLEACCESSKEY0000";

fn keys() -> NamedTempFile {
    let file = NamedTempFile::new().unwrap();
    std::fs::write(file.path(), SECRET).unwrap();
    file
}

fn aws_keys() -> NamedTempFile {
    let file = keys();
    std::fs::write(
        file.path(),
        json!({"access_key_id":ACCESS,"secret_access_key":SECRET}).to_string(),
    )
    .unwrap();
    file
}

fn azure(file: &NamedTempFile, auth: &str, extra: &[(&str, &str)]) -> Environment {
    let mut fields = vec![
        ("AUTH", auth),
        ("KEY_ORIGIN", AZURE),
        ("KEY_FILE", file.path().to_str().unwrap()),
        ("MODEL", DEPLOYMENT),
    ];
    fields.extend_from_slice(extra);
    settings(AZURE, "azure_openai", &fields)
}

fn bedrock(file: &NamedTempFile, extra: &[(&str, &str)]) -> Environment {
    let mut fields = vec![
        ("AUTH", "sigv4"),
        ("REGION", "us-east-1"),
        ("CREDENTIALS_FILE", file.path().to_str().unwrap()),
        ("MODEL", MODEL),
        ("ALLOWED_MODELS", MODEL),
    ];
    fields.extend_from_slice(extra);
    settings(BEDROCK, "bedrock", &fields)
}

#[test]
fn enterprise_bindings_validate_before_readiness() {
    let key = keys();
    let document = aws_keys();
    let azure_key = check(&azure(&key, "api_key", &[])).unwrap();
    let token = check(&azure(&key, "entra_token", &[])).unwrap();
    assert_eq!(
        azure_key.binding.destination,
        format!("{AZURE}/openai/v1/responses")
    );
    assert_eq!(azure_key.binding.model, DEPLOYMENT);
    let aws = check(&bedrock(&document, &[])).unwrap();
    assert_eq!(
        aws.binding.destination,
        format!("{BEDROCK}/model/anthropic.claude-example-v1%3A0/converse")
    );
    let identity = |ep: &Endpoint| {
        serde_json::to_string(&(&ep.binding, ep.cloud.as_ref().map(|(mode, _)| mode))).unwrap()
    };
    assert_ne!(identity(&azure_key), identity(&token));
    for ep in [&azure_key, &token, &aws] {
        assert!(!identity(ep).contains(SECRET) && !identity(ep).contains(ACCESS));
    }
    assert!(identity(&aws).contains("us-east-1"));
    for (field, env) in [
        ("REGION", azure(&key, "api_key", &[("REGION", "us-east-1")])),
        ("AUTH", azure(&key, "bearer", &[])),
        (
            "KEY_ORIGIN",
            azure(&key, "api_key", &[("KEY_ORIGIN", PUBLIC)]),
        ),
        (
            "MODEL",
            azure(&key, "api_key", &[("MODEL", "deployment/other")]),
        ),
        (
            "KEY_FILE",
            azure(
                &key,
                "api_key",
                &[("KEY_FILE", "missing-credential-sentinel")],
            ),
        ),
        ("AUTH", bedrock(&document, &[("AUTH", "api_key")])),
        ("REGION", bedrock(&document, &[("REGION", "us-east-2")])),
        ("KEY_FILE", bedrock(&document, &[("KEY_FILE", "other-key")])),
        ("MODEL", bedrock(&document, &[("MODEL", "anthropic.other")])),
        ("CREDENTIALS_FILE", bedrock(&key, &[])),
    ] {
        let error = check(&env).err().expect(field);
        assert!(error.contains(field), "{field}: {error}");
        assert!(!error.contains("sentinel") && !error.contains(SECRET));
    }
    for model in [
        "arn:aws:bedrock:us-east-1:example",
        "us.anthropic.fake-v1:0",
        "global.anthropic.model",
        "eu.amazon.model",
        "custom/model",
        "amazon.bad%2Fid",
        "amazon.bad:0:1",
    ] {
        assert!(
            check(&bedrock(
                &document,
                &[("MODEL", model), ("ALLOWED_MODELS", model)]
            ))
            .is_err(),
            "{model}"
        );
    }
    for url in [
        PUBLIC,
        "https://sample.openai.azure.com.invalid",
        "https://a.b.openai.azure.com",
        "https://sample.openai.azure.com:9443",
        "http://127.0.0.1",
    ] {
        let env = settings(
            url,
            "azure_openai",
            &[
                ("AUTH", "api_key"),
                ("KEY_ORIGIN", url),
                ("KEY_FILE", key.path().to_str().unwrap()),
            ],
        );
        assert!(check(&env).is_err());
    }
    let missing = settings(
        BEDROCK,
        "bedrock",
        &[
            ("MODEL", MODEL),
            ("REGION", "us-east-1"),
            ("AUTH", "sigv4"),
            ("ALLOWED_MODELS", MODEL),
        ],
    );
    assert!(check(&missing).err().unwrap().contains("CREDENTIALS_FILE"));
}

#[test]
fn enterprise_guide_uses_only_the_active_service() {
    let docs = include_str!("../../../../../../docs/users/enterprise.md");
    let snippets = docs
        .split("```dotenv\n")
        .skip(1)
        .map(|s| s.split_once("```").unwrap().0)
        .collect::<Vec<_>>();
    assert_eq!(snippets.len(), 2);
    for (sample, secret_path, file, model) in [
        (snippets[0], "/run/secrets/triage-azure", keys(), DEPLOYMENT),
        (
            snippets[1],
            "/run/secrets/triage-bedrock.json",
            aws_keys(),
            MODEL,
        ),
    ] {
        let envfile = NamedTempFile::new().unwrap();
        std::fs::write(
            envfile.path(),
            sample.replace(secret_path, file.path().to_str().unwrap()),
        )
        .unwrap();
        let load = |value| {
            Environment::load(
                Some(envfile.path()),
                [
                    ("AWS_PROFILE", "unused"),
                    ("AZURE_CLIENT_SECRET", "unused"),
                    ("BLKIT_AI_TRIAGE_MODEL", value),
                ],
            )
            .unwrap()
        };
        let active =
            Environment::load(Some(envfile.path()), std::iter::empty::<(&str, &str)>()).unwrap();
        assert_eq!(check(&active).unwrap().binding.model, model);
        assert!(check(&load("")).is_err());
        assert!(configure([], &load("")).unwrap().is_empty());
        if model == DEPLOYMENT {
            assert_eq!(
                check(&load("replacement")).unwrap().binding.model,
                "replacement"
            );
        }
    }
}

// Azure Responses v1. https://learn.microsoft.com/azure/ai-foundry/openai/how-to/responses
use super::wire::{RESULT, SCHEMA, attachment, completed, exchange, request};

#[tokio::test]
async fn azure_auth_and_rotation_on_one_resource() {
    let mut server = Provider::inference().await;
    for (auth, prefix, forbidden) in [
        ("api_key", "api-key: ", "authorization:"),
        ("entra_token", "authorization: Bearer ", "api-key:"),
    ] {
        let key = keys();
        let ep = check(&azure(&key, auth, &[("MEDIA", "images,pdf")])).unwrap();
        let live = simulated(ep, &server, trusted());
        let success = completed(Protocol::Responses, RESULT).to_string();
        let mut input = request();
        input.files.push(attachment("application/pdf", b"%PDF-1"));
        input
            .files
            .push(attachment("image/png", b"\x89PNG\r\n\x1a\n"));
        let (reply, wire) = exchange(&live, &mut server, input, 200, &success).await;
        assert_eq!(reply.body, RESULT.as_bytes());
        assert_eq!((reply.usage.input, reply.usage.output), (Some(11), Some(3)));
        let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /openai/v1/responses HTTP/1.1"));
        assert!(headers.contains("host: sample.openai.azure.com"));
        assert!(headers.contains(&format!("{prefix}{SECRET}")));
        assert!(!headers.contains(forbidden));
        let schema: serde_json::Value = serde_json::from_str(SCHEMA).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
            json!({
                "model":"inference-west","store":false,"max_output_tokens":128,
                "instructions":"Classify.","text":{"format":{"type":"json_schema","name":"answer","strict":true,"schema":schema}},
                "input":[{"role":"user","content":[
                    {"type":"input_text","text":r#"{"message":"hi"}"#},
                    {"type":"input_text","text":r#"{"source":"application/pdf"}"#},
                    {"type":"input_file","filename":"file-0.pdf","file_data":"data:application/pdf;base64,JVBERi0x"},
                    {"type":"input_text","text":r#"{"source":"image/png"}"#},
                    {"type":"input_image","image_url":"data:image/png;base64,iVBORw0KGgo="}
                ]}]
            })
        );
        std::fs::write(key.path(), "rotated-value").unwrap();
        for (status, body, reason) in [
            (401, SECRET, Reason::Authentication),
            (403, SECRET, Reason::Authentication),
            (302, SECRET, Reason::Rejected),
            (
                400,
                r#"{"error":{"code":"content_filter","message":"secret"}}"#,
                Reason::Refused,
            ),
            (400, r#"{"error":{"code":"bad_input"}}"#, Reason::Rejected),
            (
                200,
                r#"{"object":"response","status":"incomplete","incomplete_details":{"reason":"content_filter"}}"#,
                Reason::Refused,
            ),
            (200, "{}", Reason::InvalidResponse),
        ] {
            let (reply, wire) = exchange(&live, &mut server, request(), status, body).await;
            assert_eq!(reply.reason, Some(reason));
            assert!(reply.body.is_empty() && !wire.contains(SECRET));
            assert!(wire.contains(&format!("{prefix}rotated-value")));
        }
        let (reply, ()) = tokio::join!(live.send(request()), async { drop(server.next().await) });
        assert_eq!(reply.reason, Some(Reason::Interrupted));
        let before = server.count();
        let bad = Request {
            schema: super::wire::DECIMAL,
            ..request()
        };
        assert_eq!(live.send(bad).await.reason, Some(Reason::InvalidInput));
        std::fs::write(key.path(), "").unwrap();
        assert_eq!(
            live.send(request()).await.reason,
            Some(Reason::Authentication)
        );
        assert_eq!(server.count(), before);
    }
}

fn temporary(file: &NamedTempFile, expires: &str) {
    let keys = json!({"access_key_id":ACCESS,"secret_access_key":SECRET,
        "session_token":"example-session","expires_at":expires});
    std::fs::write(file.path(), keys.to_string()).unwrap();
}

#[tokio::test]
async fn sign_converse_with_temporary_credentials() {
    let file = aws_keys();
    let endpoint = check(&bedrock(&file, &[])).unwrap();
    temporary(&file, "2099-01-01T00:00:00Z");
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1704067200);
    let trace = NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(trace.reopen().unwrap())
        .finish();
    let headers = {
        use tracing_subscriber::util::SubscriberInitExt;
        let _guard = subscriber.set_default();
        endpoint.request_headers_at(b"{}", || time).await.unwrap()
    };
    let log = std::fs::read_to_string(trace.path()).unwrap();
    for field in [ACCESS, SECRET, "example-session"] {
        assert!(!log.contains(field), "credential field in signing trace");
    }
    // Independent reference from botocore 1.45.8 SigV4Auth on 2024-01-01 UTC,
    // POST the escaped Converse URI, content-type application/json and body {}.
    assert_eq!(headers["x-amz-date"], "20240101T000000Z");
    assert_eq!(headers["x-amz-security-token"], "example-session");
    assert!(headers["x-amz-security-token"].is_sensitive());
    assert!(headers["authorization"].is_sensitive());
    assert_eq!(
        headers["authorization"].to_str().unwrap(),
        "AWS4-HMAC-SHA256 Credential=EXAMPLEACCESSKEY0000/20240101/us-east-1/bedrock/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token, Signature=6cf702a5da4b34822bbca88d8a7ef00605df87abc6691dceadef7e19bb2a647e"
    );
    temporary(&file, "2024-01-01T00:00:00Z");
    assert!(check(&bedrock(&file, &[])).is_err());
    assert!(matches!(
        endpoint.request_headers_at(b"{}", || time).await,
        Err(Reason::Authentication)
    ));
    for document in [
        json!({"access_key_id":ACCESS,"secret_access_key":SECRET,"session_token":"test"}),
        json!({"access_key_id":ACCESS,"secret_access_key":SECRET,"expires_at":"2099-01-01T00:00:00Z"}),
        json!({"access_key_id":"ASIAEXAMPLE","secret_access_key":SECRET}),
        json!({"access_key_id":ACCESS,"secret_access_key":SECRET,"profile":"default"}),
        json!([ACCESS, SECRET, null, null]),
    ] {
        std::fs::write(file.path(), document.to_string()).unwrap();
        assert!(check(&bedrock(&file, &[])).is_err());
    }
}

#[tokio::test]
async fn converse_returns_one_signed_typed_answer() {
    let file = aws_keys();
    let mut server = Provider::inference().await;
    let ep = check(&bedrock(&file, &[("MEDIA", "images,pdf")])).unwrap();
    let live = simulated(ep, &server, trusted());
    let mut input = request();
    input.files.push(attachment("application/pdf", b"%PDF-1"));
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let mut image = STANDARD.decode(png).unwrap();
    input.files.push(attachment("image/png", &image));
    image[16..20].copy_from_slice(&8001_u32.to_be_bytes());
    let too_wide = Request {
        files: vec![attachment("image/png", &image)],
        ..request()
    };
    assert_eq!(
        live.endpoint.encode(too_wide),
        Err(Reason::UnsupportedMedia)
    );
    let response = json!({"output":{"message":{"role":"assistant","content":[{"text":RESULT}]}},
        "stopReason":"end_turn","usage":{"inputTokens":11,"outputTokens":3}});
    let (reply, wire) = exchange(&live, &mut server, input, 200, &response.to_string()).await;
    assert_eq!(reply.body, RESULT.as_bytes());
    assert_eq!((reply.usage.input, reply.usage.output), (Some(11), Some(3)));
    let (headers, body) = wire.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("POST /model/anthropic.claude-example-v1%3A0/converse HTTP/1.1"));
    assert!(headers.contains("host: bedrock-runtime.us-east-1.amazonaws.com"));
    assert!(headers.contains("authorization: AWS4-HMAC-SHA256 Credential=EXAMPLEACCESSKEY0000/"));
    assert!(headers.contains("/us-east-1/bedrock/aws4_request"));
    assert!(!headers.contains(SECRET) && !headers.contains("x-amz-security-token"));
    let mut payload: serde_json::Value = serde_json::from_str(body).unwrap();
    let schema = payload["outputConfig"]["textFormat"]["structure"]["jsonSchema"]["schema"].take();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(schema.as_str().unwrap()).unwrap(),
        serde_json::from_str::<serde_json::Value>(SCHEMA).unwrap()
    );
    assert_eq!(
        payload,
        json!({
            "system":[{"text":"Classify."}],
            "messages":[{"role":"user","content":[
                {"text":r#"{"message":"hi"}"#},
                {"text":r#"{"source":"application/pdf"}"#},
                {"document":{"format":"pdf","name":"document 1","source":{"bytes":"JVBERi0x"}}},
                {"text":r#"{"source":"image/png"}"#},
                {"image":{"format":"png","source":{"bytes":png}}}
            ]}],
            "inferenceConfig":{"maxTokens":128},
            "outputConfig":{"textFormat":{"type":"json_schema","structure":{"jsonSchema":{"name":"answer","schema":null}}}}
        })
    );
}

// Converse protocol and schema references, checked 2026-12-27.
// https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html
// https://docs.aws.amazon.com/bedrock/latest/userguide/structured-output.html
#[tokio::test]
async fn bedrock_rejects_invalid_media_and_never_continues() {
    let file = aws_keys();
    let mut server = Provider::inference().await;
    let ep = check(&bedrock(&file, &[("MEDIA", "images,pdf")])).unwrap();
    let live = simulated(ep, &server, trusted());
    let mut large = attachment("application/pdf", b"%PDF-");
    large.bytes.resize(4_500_001, 0);
    for (files, reason) in [
        (vec![large], Reason::RequestLimit),
        (
            (0..6)
                .map(|_| attachment("application/pdf", b"%PDF-1"))
                .collect(),
            Reason::RequestLimit,
        ),
        (
            vec![attachment("image/png", b"\x89PNG\r\n\x1a\n")],
            Reason::UnsupportedMedia,
        ),
    ] {
        assert_eq!(
            live.send(Request { files, ..request() }).await.reason,
            Some(reason)
        );
    }
    temporary(&file, "2001-01-01T00:00:00Z");
    assert_eq!(
        live.send(request()).await.reason,
        Some(Reason::Authentication)
    );
    assert_eq!(server.count(), 0);
    temporary(&file, "2099-01-01T00:00:00Z");
    for (stop, reason) in [
        ("guardrail_intervened", Reason::Refused),
        ("content_filtered", Reason::Refused),
        ("max_tokens", Reason::Truncated),
        ("model_context_window_exceeded", Reason::Truncated),
        ("tool_use", Reason::InvalidResponse),
        ("stop_sequence", Reason::InvalidResponse),
    ] {
        let body = json!({"output":{"message":{"role":"assistant","content":[{"text":RESULT}]}},"stopReason":stop});
        let (reply, wire) = exchange(&live, &mut server, request(), 200, &body.to_string()).await;
        assert!(wire.contains("x-amz-security-token: example-session"));
        assert_eq!(reply.reason, Some(reason));
        assert!(reply.body.is_empty());
    }
    for (stop, reason) in [
        ("guardrail_intervened", Reason::Refused),
        ("content_filtered", Reason::Refused),
        ("max_tokens", Reason::Truncated),
        ("end_turn", Reason::InvalidResponse),
    ] {
        let body = json!({"output":{"message":{"role":"assistant","content":[
            {"reasoningContent":{"redactedContent":"AA=="}},{"text":RESULT}
        ]}},"stopReason":stop});
        let (reply, _) = exchange(&live, &mut server, request(), 200, &body.to_string()).await;
        assert_eq!(reply.reason, Some(reason));
        assert!(reply.body.is_empty());
    }
    for content in [
        json!([{"text":RESULT,"toolUse":{}}]),
        json!([{"text":RESULT},{"text":"extra"}]),
        json!([]),
    ] {
        let body = json!({"output":{"message":{"role":"assistant","content":content}},"stopReason":"end_turn"});
        let (reply, _) = exchange(&live, &mut server, request(), 200, &body.to_string()).await;
        assert_eq!(reply.reason, Some(Reason::InvalidResponse));
    }
    for (status, reason) in [
        (403, Reason::Authentication),
        (429, Reason::RateLimited),
        (503, Reason::Interrupted),
        (307, Reason::Rejected),
    ] {
        let (reply, _) = exchange(&live, &mut server, request(), status, SECRET).await;
        assert!(reply.body.is_empty());
        assert_eq!(reply.reason, Some(reason));
    }
    let before = server.count();
    let (reply, ()) = tokio::join!(live.send(request()), async { drop(server.next().await) });
    assert_eq!(reply.reason, Some(Reason::Interrupted));
    assert_eq!(server.count(), before + 1);
}

#[cfg(unix)]
#[tokio::test]
async fn rotated_credentials_cannot_alias_another_active_service() {
    use std::os::unix::fs::symlink;
    let server = Provider::inference().await;
    for (aws, first, other) in [(false, keys(), keys()), (true, aws_keys(), aws_keys())] {
        let config = |file| {
            if aws {
                bedrock(file, &[])
            } else {
                azure(file, "api_key", &[])
            }
        };
        let mut fields = Vec::new();
        for (name, file) in [("TRIAGE", &first), ("OTHER", &other)] {
            let env = config(file);
            for key in env.names().filter(|k| !k.starts_with("BLKIT_AI_OTHER_")) {
                fields.push((
                    key.replace("TRIAGE", name),
                    env.get(key).unwrap().unwrap().to_owned(),
                ));
            }
        }
        let env = Environment::load(None, fields).unwrap();
        let services = [KEY, ("support", "1", "other")];
        let ep = configure(services, &env).unwrap().remove(&KEY).unwrap();
        let live = simulated(ep, &server, trusted());
        let link = tempfile::tempdir_in(first.path().parent().unwrap()).unwrap();
        for hard in [false, true] {
            let replacement = link.path().join("new");
            if hard {
                std::fs::hard_link(other.path(), &replacement).unwrap();
            } else {
                symlink(other.path(), &replacement).unwrap();
            }
            std::fs::rename(replacement, first.path()).unwrap();
            let reply =
                tokio::time::timeout(std::time::Duration::from_secs(3), live.send(request()))
                    .await
                    .unwrap();
            assert_eq!(reply.reason, Some(Reason::Authentication));
            assert!(configure(services, &env).is_err());
        }
        // An independent atomic replacement restores service without a restart.
        let fresh = if aws { aws_keys() } else { keys() };
        fresh.persist(first.path()).unwrap();
        assert!(
            live.endpoint
                .request_headers_at(b"{}", std::time::SystemTime::now)
                .await
                .is_ok()
        );
    }
    assert_eq!(server.count(), 0);
}
