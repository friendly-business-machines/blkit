use super::*;

// Synthetic fixtures checked against these API contracts on 2026-12-27.
// OpenAI v1 https://developers.openai.com/api/reference/resources/responses/methods/create
// https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create
// Anthropic v1, version 2026-10-21 https://platform.claude.com/docs/en/api/messages/create
// Gemini v1beta https://ai.google.dev/api/generate-content
// xAI v1 https://docs.x.ai/developers/rest-api-reference/inference/responses
use crate::inference::{Usage, worker::File};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const SCHEMA: &str = r#"{"type":"object","properties":{"result":{"type":"string"}},"required":["result"],"additionalProperties":false}"#;
pub(super) const RESULT: &str = r#"{"result":"billing"}"#;
const ALL: [Protocol; 5] = [
    Protocol::Responses,
    Protocol::Chat,
    Protocol::Messages,
    Protocol::Gemini,
    Protocol::Grok,
];

pub(super) fn request() -> Request {
    Request {
        peer: ["support", "1", "classify"],
        prompt: "Classify.",
        schema: SCHEMA,
        values: json!({"message":"hi"}),
        files: vec![],
        max_tokens: 128,
    }
}
fn fixture(protocol: Protocol) -> Endpoint {
    match protocol {
        Protocol::Converse => unreachable!("Converse uses signed fixtures"),
        Protocol::Responses => service(PUBLIC, "openai", &[("MEDIA", "images,pdf")]),
        Protocol::Chat => service(
            PUBLIC,
            "openai",
            &[("PROTOCOL", "chat-completions"), ("MEDIA", "images")],
        ),
        Protocol::Messages => service(
            "https://api.anthropic.com",
            "anthropic",
            &[("MEDIA", "images,pdf")],
        ),
        Protocol::Gemini => service(
            "https://generativelanguage.googleapis.com",
            "gemini",
            &[("MEDIA", "images,pdf")],
        ),
        Protocol::Grok => service("https://api.grok.com", "xai", &[("MEDIA", "images")]),
    }
}

pub(super) fn completed(protocol: Protocol, text: &str) -> Value {
    match protocol {
        Protocol::Converse => unreachable!("Converse uses signed fixtures"),
        Protocol::Chat => {
            json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":text}}],"usage":{"prompt_tokens":11,"completion_tokens":3}})
        }
        Protocol::Messages => {
            json!({"type":"message","role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":text}],"usage":{"input_tokens":11,"output_tokens":3}})
        }
        Protocol::Gemini => {
            json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":text}]}}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":3}})
        }
        Protocol::Responses | Protocol::Grok => {
            json!({"object":"response","status":"completed","output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":text}]}],"usage":{"input_tokens":11,"output_tokens":3}})
        }
    }
}
pub(super) async fn exchange(
    client: &Live,
    server: &mut Provider,
    input: Request,
    status: u16,
    body: &str,
) -> (Reply, String) {
    let before = server.count();
    let response = async {
        let event = server.next().await;
        let wire = event.request.clone();
        event.json(status, body).await;
        wire
    };
    let (reply, wire) = tokio::time::timeout(Duration::from_secs(6), async {
        tokio::join!(client.send(input), response)
    })
    .await
    .expect("one bounded call");
    assert_eq!(server.count(), before + 1);
    (reply, wire)
}

pub(super) fn attachment(media: &str, bytes: &[u8]) -> File {
    File {
        port: "source",
        media: media.into(),
        bytes: bytes.to_vec(),
    }
}

#[tokio::test]
async fn documented_protocols_send_exact_requests() {
    let mut server = Provider::inference().await;
    for protocol in ALL {
        let client = simulated(fixture(protocol), &server, trusted());
        let mut input = request();
        input.files.push(File {
            port: "note",
            media: "text/plain".into(),
            bytes: "café".as_bytes().to_vec(),
        });
        let pdf = matches!(
            protocol,
            Protocol::Messages | Protocol::Gemini | Protocol::Responses
        );
        if pdf {
            input.files.push(attachment("application/pdf", b"%PDF-1"))
        }
        input.files.push(File {
            port: "photo",
            media: "image/png".into(),
            bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
        });
        let (reply, wire) = exchange(
            &client,
            &mut server,
            input,
            200,
            &completed(protocol, RESULT).to_string(),
        )
        .await;
        assert_eq!(reply.reason, None);
        assert_eq!(reply.body, RESULT.as_bytes());
        assert_eq!(
            reply.usage,
            Usage {
                input: Some(11),
                output: Some(3)
            }
        );
        let (head, body) = wire.split_once("\r\n\r\n").unwrap();
        let schema: Value = serde_json::from_str(SCHEMA).unwrap();
        let data = r#"{"message":"hi"}"#;
        let note = r#"{"note":"café"}"#;
        let source = r#"{"source":"application/pdf"}"#;
        let photo = r#"{"photo":"image/png"}"#;
        let image = "data:image/png;base64,iVBORw0KGgo=";
        let (origin, path, key, mut expected) = match protocol {
            Protocol::Converse => unreachable!("Converse uses signed fixtures"),
            Protocol::Responses | Protocol::Grok => {
                let mut parts = vec![
                    json!({"type":"input_text","text":data}),
                    json!({"type":"input_text","text":note}),
                ];
                if protocol == Protocol::Responses {
                    parts.push(json!({"type":"input_text","text":source}));
                    parts.push(json!({"type":"input_file","filename":"file-1.pdf","file_data":"data:application/pdf;base64,JVBERi0x"}));
                }
                parts.push(json!({"type":"input_text","text":photo}));
                parts.push(json!({"type":"input_image","image_url":image}));
                (
                    if protocol == Protocol::Responses {
                        "api.openai.com"
                    } else {
                        "api.grok.com"
                    },
                    "/v1/responses",
                    "authorization: Bearer ",
                    json!({
                        "model":"synthetic-1","store":false,"instructions":"Classify.","input":[{"role":"user","content":parts}],
                        "max_output_tokens":128,"text":{"format":{"name":"answer","type":"json_schema","strict":true,"schema":schema}}
                    }),
                )
            }
            Protocol::Chat => (
                "api.openai.com",
                "/v1/chat/completions",
                "authorization: Bearer ",
                json!({
                    "model":"synthetic-1","store":false,"stream":false,"max_completion_tokens":128,
                    "messages":[{"role":"system","content":"Classify."},{"role":"user","content":[{"type":"text","text":data},{"type":"text","text":note},{"type":"text","text":photo},{"type":"image_url","image_url":{"url":image}}]}],
                    "response_format":{"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":schema}}
                }),
            ),
            Protocol::Messages => (
                "api.anthropic.com",
                "/v1/messages",
                "x-api-key: ",
                json!({
                    "model":"synthetic-1","system":"Classify.","max_tokens":128,
                    "messages":[{"role":"user","content":[{"type":"text","text":data},{"type":"text","text":note},{"type":"text","text":source},
                    {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"JVBERi0x"}},
                    {"type":"text","text":photo},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]}],
                    "output_config":{"format":{"type":"json_schema","schema":schema}}
                }),
            ),
            Protocol::Gemini => (
                "generativelanguage.googleapis.com",
                "/v1beta/models/synthetic-1:generateContent",
                "x-goog-api-key: ",
                json!({
                    "systemInstruction":{"parts":[{"text":"Classify."}]},
                    "contents":[{"role":"user","parts":[{"text":data},{"text":note},{"text":source},
                    {"inlineData":{"mimeType":"application/pdf","data":"JVBERi0x"}},
                    {"text":photo},{"inlineData":{"mimeType":"image/png","data":"iVBORw0KGgo="}}]}],
                    "generationConfig":{"maxOutputTokens":128,"responseMimeType":"application/json","responseJsonSchema":schema}
                }),
            ),
        };
        if protocol == Protocol::Grok {
            expected.as_object_mut().unwrap().remove("instructions");
            expected["input"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"role":"system","content":"Classify."}));
        }
        assert_eq!(
            head.lines().next().unwrap(),
            format!("POST {path} HTTP/1.1")
        );
        assert!(head.lines().any(|l| l == format!("host: {origin}")));
        assert!(head.lines().any(|l| l == format!("{key}{SECRET}")));
        assert_eq!(head.matches(SECRET).count(), 1);
        assert_eq!(
            head.contains("anthropic-version: 2026-10-21"),
            protocol == Protocol::Messages
        );
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
    }
}

fn refusal(p: Protocol) -> Value {
    match p {
        Protocol::Chat => {
            json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","refusal":"no","content":null}}]})
        }
        Protocol::Messages => {
            json!({"type":"message","role":"assistant","stop_reason":"refusal","content":[]})
        }
        Protocol::Gemini => json!({"promptFeedback":{"blockReason":"SAFETY"}}),
        _ => {
            json!({"object":"response","status":"completed","output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"refusal","refusal":"no"}]}]})
        }
    }
}
fn truncated(p: Protocol) -> Value {
    match p {
        Protocol::Chat => json!({"choices":[{"finish_reason":"length"}]}),
        Protocol::Messages => {
            json!({"type":"message","role":"assistant","stop_reason":"max_tokens","content":[]})
        }
        Protocol::Gemini => json!({"candidates":[{"finishReason":"MAX_TOKENS"}]}),
        _ => {
            json!({"object":"response","status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}})
        }
    }
}
fn custom(p: Protocol) -> Endpoint {
    let value = if p == Protocol::Chat {
        "chat-completions"
    } else {
        "responses"
    };
    service(
        "https://compatible.test",
        "openai",
        &[("AUTH", "bearer"), ("PROTOCOL", value)],
    )
}

#[tokio::test]
async fn finish_reasons_and_approved_custom_origins() {
    let mut server = Provider::inference().await;
    for p in ALL {
        let mut endpoints = vec![fixture(p)];
        if matches!(p, Protocol::Chat | Protocol::Responses) {
            endpoints.push(custom(p))
        }
        for endpoint in endpoints {
            let url = reqwest::Url::parse(&endpoint.binding.destination).unwrap();
            let client = simulated(endpoint, &server, trusted());
            let mut success = completed(p, RESULT);
            success.as_object_mut().unwrap().remove("usage");
            success.as_object_mut().unwrap().remove("usageMetadata");
            for (body, reason) in [
                (success, None),
                (refusal(p), Some(Reason::Refused)),
                (truncated(p), Some(Reason::Truncated)),
                (
                    json!({"error":{"message":"sentinel"}}),
                    Some(Reason::InvalidResponse),
                ),
            ] {
                let (reply, wire) =
                    exchange(&client, &mut server, request(), 200, &body.to_string()).await;
                assert_eq!(reply.reason, reason);
                assert_eq!(reply.usage, Usage::default());
                assert!(wire.contains(&format!("host: {}\r\n", url.host_str().unwrap())));
                assert!(wire.starts_with(&format!("POST {} HTTP", url.path())));
                if reason.is_none() {
                    assert_eq!(reply.body, RESULT.as_bytes())
                } else {
                    assert!(reply.body.is_empty())
                }
            }
        }
    }
}

pub(super) const DECIMAL: &str = r#"{"type":"object","properties":{"result":{"type":"string","pattern":"^-?(0|[1-9][0-9]*)(\\.[0-9]+)?$"}},"required":["result"],"additionalProperties":false}"#;

#[tokio::test]
async fn schema_and_media_limits_fail_before_disclosure() {
    let server = Provider::inference().await;
    for p in ALL {
        let mut ep = fixture(p);
        let input = || Request {
            schema: DECIMAL,
            ..request()
        };
        assert_eq!(ep.encode(input()).is_ok(), p != Protocol::Gemini);
        for kind in [
            "image/jpeg",
            "image/png",
            "text/plain",
            "text/markdown",
            "application/json",
            "application/pdf",
        ] {
            let mut req = request();
            let bytes: &[u8] = match kind {
                "image/jpeg" => b"\xff\xd8\xff",
                "image/png" => b"\x89PNG\r\n\x1a\n",
                "application/pdf" => b"%PDF-1",
                "application/json" => b"{}",
                _ => b"utf8",
            };
            req.files.push(attachment(kind, bytes));
            let unsupported =
                kind == "application/pdf" && matches!(p, Protocol::Chat | Protocol::Grok);
            assert_eq!(ep.encode(req).is_ok(), !unsupported, "{p:?} {kind}");
        }
        ep.images = false;
        ep.pdf = false;
        let mut live = simulated(ep, &server, trusted());
        for (kind, bytes) in [
            ("image/jpeg", b"\xff\xd8\xff".as_slice()),
            ("application/pdf", b"%PDF-"),
            ("text/plain", b"\xff"),
        ] {
            let mut input = request();
            input.files.push(attachment(kind, bytes));
            assert_eq!(
                live.send(input).await.reason,
                Some(Reason::UnsupportedMedia)
            );
        }
        if p == Protocol::Gemini {
            assert_eq!(live.send(input()).await.reason, Some(Reason::InvalidInput));
        }
        for schema in [
            "bad",
            "{}",
            r#"{"type":"object","properties":{},"required":[],"additionalProperties":true}"#,
        ] {
            assert_eq!(
                live.send(Request {
                    schema,
                    ..request()
                })
                .await
                .reason,
                Some(Reason::InvalidInput)
            );
        }
        let exact = live.endpoint.encode(request()).unwrap().len();
        live.endpoint.binding.max_request = exact - 1;
        assert_eq!(
            live.send(request()).await.reason,
            Some(Reason::RequestLimit)
        );
        assert_eq!(server.count(), 0);
    }
}

fn tool_response(p: Protocol) -> Value {
    let mut v = completed(p, RESULT);
    match p {
        Protocol::Chat => v["choices"][0]["message"]["tool_calls"] = json!([{"type":"function"}]),
        Protocol::Messages => v["content"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"tool_use"})),
        Protocol::Gemini => {
            v["candidates"][0]["content"]["parts"][0]["functionCall"] = json!({"name":"untrusted"})
        }
        _ => v["output"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call"})),
    }
    v
}
fn multiple(p: Protocol) -> Value {
    let mut v = completed(p, RESULT);
    let key = match p {
        Protocol::Gemini => "candidates",
        Protocol::Chat => "choices",
        Protocol::Messages => "content",
        _ => "output",
    };
    let list = v[key].as_array_mut().unwrap();
    list.push(list[0].clone());
    v
}

#[tokio::test]
async fn all_protocols_bound_and_redact_untrusted_replies() {
    use Reason::*;
    let mut server = Provider::inference().await;
    for p in ALL {
        let mut live = simulated(fixture(p), &server, trusted());
        live.endpoint.binding.max_response = 2048;
        let invalid = tool_response(p).to_string();
        let duplicate = multiple(p).to_string();
        let huge = "x".repeat(2050);
        for (status, body, reason) in [
            (200, "{", InvalidResponse),
            (200, "{}", InvalidResponse),
            (200, &invalid, InvalidResponse),
            (200, &duplicate, InvalidResponse),
            (200, &huge, ResponseLimit),
            (401, SECRET, Authentication),
            (403, SECRET, Authentication),
            (429, SECRET, RateLimited),
            (400, SECRET, Rejected),
            (503, SECRET, Interrupted),
            (408, SECRET, Interrupted),
        ] {
            let (reply, _) = exchange(&live, &mut server, request(), status, body).await;
            assert_eq!(reply.reason, Some(reason), "{p:?} {status}");
            assert_eq!(reply.status, Some(status));
            assert!(reply.body.is_empty());
        }
        let before = server.count();
        let (reply, ()) = tokio::join!(live.send(request()), async { drop(server.next().await) });
        assert_eq!(reply.reason, Some(Interrupted));
        let call = live.send(request());
        let waiting =
            tokio::select! {_ = call=>panic!("completed before reply"),event=server.next()=>event};
        drop(waiting);
        assert_eq!(server.count(), before + 2);
    }
}

#[test]
fn malformed_decimals_and_duplicate_fields_survive_envelope_decoding_for_rejection() {
    use crate::{
        compiled_graph::Producer,
        fixture::Fixture,
        inference::{Contract, Inference, MAX_RESPONSE},
    };
    struct Amount;
    impl Producer<Fixture> for Amount {
        const NODE: &'static str = "amount";
    }
    impl From<Amount> for Value {
        fn from(_: Amount) -> Value {
            json!("accepted")
        }
    }
    let call = Inference::<Fixture>::bind::<Amount, rust_decimal::Decimal>(
        Contract {
            namespace: "shop",
            version: "1",
            service: "classify",
            prompt: "Read amount.",
            schema: DECIMAL,
            timeout: Duration::from_secs(5),
            reads_files: false,
            produces_files: false,
        },
        |_, _| unreachable!(),
        |_| Ok(vec![]),
        |_, _| Ok(Amount),
        |_, _| unreachable!(),
    );
    for p in ALL {
        for text in [
            r#"{"result":1}"#,
            r#"{"result":"2","result":"3"}"#,
            r#"{"result":"0.123456789012345678901234567891"}"#,
            r#"{"result":"9","other":1}"#,
            "{}",
            "x",
        ] {
            let raw = Reply::completed(completed(p, text).to_string().into_bytes());
            let reply = p.decode(raw);
            assert_eq!(reply.body, text.as_bytes());
            assert!(matches!(
                reply.decode(&call, MAX_RESPONSE),
                Err(Reason::InvalidResponse)
            ));
        }
    }
}

#[tokio::test]
async fn anonymous_loopback_is_explicit_and_credential_free() {
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    for (p, name) in [
        (Protocol::Responses, "responses"),
        (Protocol::Chat, "chat-completions"),
    ] {
        let endpoint = check(&settings(
            &origin,
            "openai",
            &[("AUTH", "none"), ("PROTOCOL", name)],
        ))
        .unwrap();
        let client = crate::transport::client_builder(RootCertStore::empty(), false)
            .unwrap()
            .build()
            .unwrap();
        let live = Live { endpoint, client };
        let service = async {
            let mut stream = BufReader::new(listener.accept().await.unwrap().0);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(stream.read_line(&mut head).await.unwrap() > 0)
            }
            assert!(!head.contains("authorization") && !head.contains("key"));
            let len = head
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            stream.read_exact(&mut vec![0; len]).await.unwrap();
            let body = completed(p, RESULT).to_string();
            stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        };
        let (reply, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(live.send(request()), service)
        })
        .await
        .unwrap();
        assert_eq!(reply.body, RESULT.as_bytes());
    }
}

#[test]
fn invalid_utf8_in_ignored_metadata_rejects_the_whole_reply() {
    for protocol in ALL {
        let mut bytes = completed(protocol, RESULT).to_string().into_bytes();
        bytes.splice(1..1, b"\"extra\":\"\xff\",".iter().copied());
        let reply = protocol.decode(Reply::completed(bytes));
        assert_eq!(reply.reason, Some(Reason::InvalidResponse));
    }
}

#[test]
fn positional_arrays_cannot_stand_in_for_records() {
    let message = json!({"role":"assistant","content":RESULT});
    for value in [
        json!([[{"finish_reason":"stop","message":message}],null,null]),
        json!({"choices":[["stop",message]]}),
        json!({"choices":[{"finish_reason":"stop","message":message}],"usage":[1,2]}),
    ] {
        let reply = Protocol::Chat.decode(Reply::completed(value.to_string().into_bytes()));
        assert_eq!(reply.reason, Some(Reason::InvalidResponse));
    }
    let duplicate = br#"{"choices":[],"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"ok"}}]}"#;
    assert_eq!(
        Protocol::Chat
            .decode(Reply::completed(duplicate.to_vec()))
            .reason,
        Some(Reason::InvalidResponse)
    );
}

#[tokio::test]
async fn direct_send_respects_attachment_limits() {
    let server = Provider::inference().await;
    let mut live = simulated(fixture(Protocol::Responses), &server, trusted());
    live.endpoint.binding.max_files = 2;
    live.endpoint.binding.max_file_bytes = 4;
    for (files, reason) in [
        (vec![b"a".as_slice(), b"b", b"c"], Reason::InvalidInput),
        (vec![b"abc".as_slice(), b"de"], Reason::RequestLimit),
    ] {
        let input = Request {
            files: files.iter().map(|b| attachment("text/plain", b)).collect(),
            ..request()
        };
        let reply = tokio::time::timeout(Duration::from_secs(2), live.send(input))
            .await
            .unwrap();
        assert_eq!(reply.reason, Some(reason));
    }
    assert_eq!(server.count(), 0);
}

#[test]
fn only_final_messages_supply_a_response() {
    let mut body = completed(Protocol::Responses, "intermediate");
    let decode =
        |v: &Value| Protocol::Responses.decode(Reply::completed(v.to_string().into_bytes()));
    for phase in ["unknown", "commentary"] {
        body["output"][0]["phase"] = json!(phase);
        assert_eq!(decode(&body).reason, Some(Reason::InvalidResponse));
    }
    let mut final_answer = completed(Protocol::Responses, RESULT)["output"][0].take();
    final_answer["phase"] = json!("final_answer");
    body["output"].as_array_mut().unwrap().push(final_answer);
    assert_eq!(decode(&body).body, RESULT.as_bytes());
}

#[tokio::test]
async fn openai_schema_name_limit_counts_nested_unicode_characters() {
    let server = Provider::inference().await;
    let input = |length| {
        let name = "é".repeat(length);
        let schema = json!({"type":"object","properties":{"outer":{"type":"object",
            "properties":{(name.clone()):{"type":"string"}},"required":[name],"additionalProperties":false}},
            "required":["outer"],"additionalProperties":false});
        Request {
            schema: schema.to_string().leak(),
            ..request()
        }
    };
    for p in [Protocol::Responses, Protocol::Chat] {
        let live = simulated(fixture(p), &server, trusted());
        assert!(live.endpoint.encode(input(119995)).is_ok());
        let reply = tokio::time::timeout(Duration::from_secs(2), live.send(input(119996)))
            .await
            .unwrap();
        assert_eq!(reply.reason, Some(Reason::InvalidInput));
    }
    assert_eq!(server.count(), 0);
}

#[tokio::test]
async fn gemini_blocked_ratings_override_completed_text() {
    let mut server = Provider::inference().await;
    let p = Protocol::Gemini;
    let live = simulated(fixture(p), &server, trusted());
    let mut prompt = completed(p, RESULT);
    prompt["promptFeedback"] = json!({"safetyRatings":[{"blocked":true}]});
    let mut candidate = completed(p, RESULT);
    candidate["candidates"][0]["safetyRatings"] = json!([{"blocked":false},{"blocked":true}]);
    for (body, reason) in [
        (prompt, Reason::Refused),
        (candidate, Reason::Refused),
        (
            json!({"candidates":[{"finishReason":"ESCALATION"}]}),
            Reason::Refused,
        ),
        (
            json!({"candidates":[{"finishReason":"CONTINUATION"}]}),
            Reason::Truncated,
        ),
    ] {
        let (reply, _) = exchange(&live, &mut server, request(), 200, &body.to_string()).await;
        assert_eq!(reply.reason, Some(reason));
        assert!(reply.body.is_empty());
    }
}

#[cfg(feature = "local-persistence")]
use crate::{
    compiled_graph::{GraphDefinition, GraphLink, GraphNode, GraphNodeKind, Producer},
    fixture::Fixture,
    inference::{Bound, Contract, Inference},
    runtime::{Engine, LocalStore},
};
#[cfg(feature = "local-persistence")]
#[path = "../../../../tests/fixtures/inference.rs"]
mod example;

#[cfg(feature = "local-persistence")]
// The CLI test covers a generated binary on two custom OpenAI endpoints.
// Exercise distinct canonical hosts here, where only the test connector
// can direct the worker to loopback.
#[tokio::test]
async fn one_worker_graph_uses_distinct_backends() {
    for p in ALL {
        let mut server = Provider::inference().await;
        let live = simulated(fixture(p), &server, trusted());
        let mut services = Registry::default();
        services
            .insert(("demo", "1", "analysis"), Arc::new(live))
            .unwrap();
        let definitions = services.install(vec![example::graph()]).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db = LocalStore::open(&dir.path().join("db")).await.unwrap();
        let engine = Engine::new(
            crate::runtime::Registry::new(definitions).unwrap(),
            db.clone(),
            1,
        )
        .unwrap();
        let id = engine
            .start("demo", "1", "check", json!({"message":"hi"}))
            .await
            .unwrap();
        let call = server.next().await;
        assert!(call.request.contains("Describe the message"));
        call.json(200, &completed(p, RESULT).to_string()).await;
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let item = db.get(&id).await.unwrap().unwrap();
                assert_ne!(item.status, "failed", "{:?}", item.error);
                if item.status == "completed" {
                    assert_eq!(item.result, Some(json!("billing")));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(server.count(), 1);
    }
}
