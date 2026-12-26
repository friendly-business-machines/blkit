use super::*;
use crate::outbound::Request;
use rustls::pki_types::{CertificateDer, pem::PemObject};
use std::{path::PathBuf, time::Duration};

#[path = "../../../tests/fixtures/https.rs"]
mod https;
use https::Provider;

const BEARER: Service = Service {
    name: "carrier",
    bearer: true,
};
const ANON: Service = Service {
    name: "carrier",
    bearer: false,
};
const BASE: &str = "BLKIT_HTTP_CARRIER_BASE_URL";
const PIN: &str = "BLKIT_HTTP_CARRIER_ORIGIN";
const TOKEN: &str = "BLKIT_HTTP_CARRIER_TOKEN_FILE";
const SECRET: &str = "sentinel-private-token";

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, data: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, data).unwrap();
        path
    }

    fn config(&self, origin: &str, token: &str) -> PathBuf {
        let path = self.write("token", token);
        self.write("selected.env", &format!(
            "{ALLOWED}=https://other.example,{origin}\n{BASE}={origin}/\n{PIN}={origin}\n{TOKEN}={}\n", path.display()
        ))
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn attempt(service: Service, post: bool) -> Attempt {
    Attempt {
        request: Request {
            service,
            path: "/quotes",
            query: if post {
                String::new()
            } else {
                "q=%E2%82%AC%20%26%3D".to_owned()
            },
            body: post.then(|| br#"{"destination":"0800"}"#.to_vec()),
            provider: post,
            timeout: Duration::from_secs(5),
            retry: None,
            namespace: "shipping",
            version: "1",
            peer: "shipping_quote",
            inputs: serde_json::Value::Null,
        },
        instance: "instance".into(),
        operation: "operation".into(),
        ordinal: 1,
    }
}

fn trusted() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots
        .add(
            CertificateDer::from_pem_slice(include_bytes!(
                "../../../tests/fixtures/postgres-tls/ca.pem"
            ))
            .unwrap(),
        )
        .unwrap();
    roots
}

fn live(origin: &str, service: Service) -> Live {
    let files = Files::new();
    let path = files.config(origin, SECRET);
    let env = Environment::load(Some(&path), [] as [(&str, &str); 0]).unwrap();
    Live::new(&[service], &env, trusted()).unwrap()
}

#[test]
fn only_bare_https_origins_are_accepted_before_url_normalization() {
    for (input, canonical) in [
        ("HTTPS://Provider.Example:443/", "https://provider.example"),
        ("https://[::1]:8443", "https://[::1]:8443"),
    ] {
        assert_eq!(canonical_origin(input).as_deref(), Some(canonical));
    }
    for input in [
        "http://provider",
        "https:///provider",
        "https://@provider",
        "https://name:secret@provider",
        "https://provider?",
        "https://provider#",
        "https://provider/subpath",
        "https://provider//",
        "https://provider/..",
        "https://provider/%2e",
        "https://provider\\",
        "https://prov\nider",
        "https://provider:",
        "https://provider:0",
        "https://provider:65536",
        "https://host..example",
    ] {
        assert_eq!(canonical_origin(input), None, "{input}");
    }
}

#[test]
fn process_overlays_selected_file_even_if_empty_and_fields_never_leak() {
    let files = Files::new();
    let path = files.config("https://example.com", SECRET);
    let rejected = |key: &str, value: &str, expected: &str| {
        let env = Environment::load(Some(&path), [(key, value)]).unwrap();
        let error = Live::new(&[BEARER], &env, trusted()).err().unwrap();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains(SECRET));
        assert!(!error.contains("example"));
    };
    for (key, value, expected) in [
        (ALLOWED, "", ALLOWED),
        (
            ALLOWED,
            "https://example.com,https://bad.example/path",
            ALLOWED,
        ),
        (BASE, "", BASE),
        (BASE, "https://disallowed.example", BASE),
        (BASE, "https://other.example", PIN),
        (BASE, "https://sentinel-private-token@example.com", BASE),
        (PIN, "https://example.com:444", PIN),
        (TOKEN, SECRET, TOKEN),
    ] {
        rejected(key, value, expected);
    }
    for token in [
        "",
        "\n",
        "ab\ncd",
        "ab\r",
        "sentinel-private-token\n\n",
        "ab\tcd",
    ] {
        let token_path = files.write("token", token);
        rejected(TOKEN, token_path.to_str().unwrap(), TOKEN);
    }
    let anon = Environment::load(Some(&path), [(TOKEN, SECRET)]).unwrap();
    assert!(Live::new(&[ANON], &anon, trusted()).is_ok());
    assert!(
        Live::new(&[ANON, BEARER], &anon, trusted())
            .err()
            .unwrap()
            .contains("conflicting authentication")
    );
    for missing in [ALLOWED, BASE, PIN, TOKEN] {
        let env = Environment::load(
            None,
            [
                (ALLOWED, "https://example.com"),
                (BASE, "https://example.com"),
                (PIN, "https://example.com"),
                (TOKEN, SECRET),
            ]
            .into_iter()
            .filter(|(key, _)| *key != missing),
        )
        .unwrap();
        let error = Live::new(&[BEARER], &env, trusted()).err().unwrap();
        assert!(error.contains(missing), "{error}");
        assert!(!error.contains(SECRET));
    }
}

#[tokio::test]
async fn trusted_origin_sends_exact_post_with_snapshotted_bearer_and_key() {
    let mut provider = Provider::start().await;
    let files = Files::new();
    let path = files.config(&provider.origin, &format!("{SECRET}\r\n"));
    let load = || {
        let env = Environment::load(Some(&path), [] as [(&str, &str); 0]).unwrap();
        Live::new(&[BEARER], &env, trusted()).unwrap()
    };
    let first = load();
    files.write("token", "rotated-token\n");
    for (client, token) in [(first, SECRET), (load(), "rotated-token")] {
        assert_eq!(client.origin(BEARER).unwrap(), provider.origin);
        assert!(client.origin(ANON).is_err());
        let (reply, ()) = tokio::join!(client.send(attempt(BEARER, true)), async {
            let exchange = provider.next().await;
            assert!(exchange.request.starts_with("POST /quotes HTTP/1.1\r\n"));
            assert!(exchange.request.contains("accept-encoding: identity\r\n"));
            assert!(
                exchange
                    .request
                    .contains(&format!("authorization: Bearer {token}\r\n"))
            );
            assert!(exchange.request.contains("idempotency-key: operation\r\n"));
            assert!(
                exchange
                    .request
                    .contains("content-type: application/json\r\n")
            );
            assert!(exchange.request.ends_with(r#"{"destination":"0800"}"#));
            exchange.json(200, "{}").await;
        });
        assert_eq!(
            reply,
            Reply::Response {
                status: 200,
                body: b"{}".to_vec()
            }
        );
    }
    assert_eq!(provider.count(), 2);
}

#[tokio::test]
async fn connection_certificate_and_hostname_failures_precede_transmission() {
    let provider = Provider::start().await;
    let files = Files::new();
    let path = files.config(&provider.origin, SECRET);
    let env = Environment::load(Some(&path), [] as [(&str, &str); 0]).unwrap();
    let untrusted = Live::new(&[BEARER], &env, RootCertStore::empty()).unwrap();
    let mismatched = live(&provider.origin.replace("localhost", "127.0.0.1"), BEARER);
    for client in [untrusted, mismatched] {
        assert_eq!(client.send(attempt(BEARER, true)).await, Reply::Tls);
    }
    assert_eq!(provider.count(), 0);
    let client = live(&provider.origin, BEARER);
    drop(provider);
    tokio::task::yield_now().await;
    assert_eq!(client.send(attempt(BEARER, true)).await, Reply::Connection);
}

#[tokio::test]
async fn anonymous_get_no_cookies_or_retries_and_bearer_redirect_stays_put() {
    let mut provider = Provider::start().await;
    let target = Provider::start().await;
    let anon = live(&provider.origin, ANON);
    let auth = live(&provider.origin, BEARER);
    let (reply, ()) = tokio::join!(auth.send(attempt(BEARER, true)), async {
        let mut exchange = provider.next().await;
        exchange.write(format!("HTTP/1.1 307 Redirect\r\nLocation: {}/secret\r\nX-Secret: {SECRET}\r\nContent-Length: {}\r\n\r\n{SECRET}", target.origin, SECRET.len()).as_bytes()).await;
    });
    assert_eq!(
        reply,
        Reply::Response {
            status: 307,
            body: vec![]
        }
    );
    assert_eq!(target.count(), 0);
    for status in [Some(503), None] {
        let (reply, ()) = tokio::join!(anon.send(attempt(ANON, false)), async {
            let mut exchange = provider.next().await;
            assert!(
                exchange
                    .request
                    .starts_with("GET /quotes?q=%E2%82%AC%20%26%3D HTTP/1.1\r\n")
            );
            for header in ["cookie:", "authorization:", "idempotency-key:"] {
                assert!(!exchange.request.to_lowercase().contains(header));
            }
            if let Some(status) = status {
                exchange.write(format!("HTTP/1.1 {status} Error\r\nSet-Cookie: token={SECRET}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await;
            }
        });
        let expected = status.map_or(Reply::Interrupted(None), |status| Reply::Response {
            status,
            body: vec![],
        });
        assert_eq!(reply, expected);
    }
    assert_eq!(provider.count(), 3);
}

#[tokio::test]
async fn streamed_responses_reject_invalid_headers_oversize_and_interrupted_body() {
    let mut provider = Provider::start().await;
    let client = live(&provider.origin, ANON);
    for (fields, body, expected) in [
        (
            "Content-Type: Application/Quote+JSON; charset=utf-8\r\nContent-Encoding: identity\r\nContent-Length: 2",
            "{}",
            Reply::Response {
                status: 201,
                body: b"{}".to_vec(),
            },
        ),
        ("Content-Type: text/json", "{}", Reply::InvalidResponse(201)),
        (
            "Content-Type: application/json+xml",
            "{}",
            Reply::InvalidResponse(201),
        ),
        (
            "Content-Type: application/json\r\nContent-Encoding: gzip",
            "{}",
            Reply::InvalidResponse(201),
        ),
        (
            "Content-Type: application/json\r\nContent-Type: text/plain",
            "{}",
            Reply::InvalidResponse(201),
        ),
        (
            "Content-Type: application/json\r\nContent-Length: 1048577",
            "{}",
            Reply::ResponseLimit(201),
        ),
        (
            "Content-Type: application/json\r\nContent-Length: 10",
            "{}",
            Reply::Interrupted(Some(201)),
        ),
    ] {
        let (reply, ()) = tokio::join!(client.send(attempt(ANON, false)), async {
            provider
                .next()
                .await
                .write(format!("HTTP/1.1 201 Created\r\n{fields}\r\n\r\n{body}").as_bytes())
                .await;
        });
        assert_eq!(reply, expected, "{fields}");
    }
    // A declared chunk size alone is not the body. Read exactly up to the
    // limit and reject the next chunk without waiting for the terminating one.
    let (reply, pending) = tokio::join!(client.send(attempt(ANON, false)), async {
        let mut exchange = provider.next().await;
        exchange.write(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n100000\r\n").await;
        exchange.write(&vec![b'x'; BODY_LIMIT]).await;
        exchange.write(b"\r\n1\r\ny\r\n").await;
        exchange
    });
    assert_eq!(reply, Reply::ResponseLimit(200));
    drop(pending);
}

#[tokio::test]
async fn timeouts_cover_headers_and_stream_preserving_observed_status() {
    let mut provider = Provider::start().await;
    let client = live(&provider.origin, ANON);
    for status in [None, Some(200)] {
        let mut call = attempt(ANON, false);
        call.request.timeout = Duration::from_secs(1);
        let (reply, _pending) = tokio::join!(client.send(call), async {
            let mut exchange = provider.next().await;
            if status.is_some() {
                exchange.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{").await;
            }
            exchange
        });
        assert_eq!(reply, Reply::Timeout(status));
    }
    assert_eq!(provider.count(), 2);
}

#[tokio::test]
async fn request_limits_include_origin_path_separator_and_exact_json_bytes() {
    let mut provider = Provider::start().await;
    let client = live(&provider.origin, ANON);
    for post in [false, true] {
        for extra in [1, 0] {
            let mut call = attempt(ANON, post);
            if post {
                call.request.body = Some(vec![b'x'; BODY_LIMIT + extra]);
            } else {
                call.request.query =
                    "a".repeat(URL_LIMIT - provider.origin.len() - "/quotes?".len() + extra);
            }
            if extra > 0 {
                assert_eq!(client.send(call).await, Reply::RequestLimit);
            } else {
                let (reply, ()) = tokio::join!(client.send(call), async {
                    provider.next().await.json(200, "{}").await;
                });
                assert_eq!(
                    reply,
                    Reply::Response {
                        status: 200,
                        body: b"{}".to_vec()
                    }
                );
            }
        }
    }
    assert_eq!(provider.count(), 2);
}

#[tokio::test]
async fn two_deployments_one_binary_no_ambient_proxy() {
    const CHILD: &str = "BLKIT_TEST_SELECTED_ENV";
    if let Some(path) = std::env::var_os(CHILD) {
        let client = Live::load(&[BEARER], Some(Path::new(&path))).unwrap();
        assert!(
            client
                .origin(BEARER)
                .unwrap()
                .starts_with("https://localhost:")
        );
        assert_eq!(
            client.send(attempt(BEARER, true)).await,
            Reply::Response {
                status: 200,
                body: b"{}".to_vec()
            }
        );
        return;
    }
    let files = Files::new();
    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
    let mut staging = Provider::start().await;
    let mut production = Provider::start().await;
    for (provider, token) in [
        (&mut staging, "stage-token"),
        (&mut production, "prod-token"),
    ] {
        let selected = files.config(&provider.origin, token);
        // Make the selected file unusable without the process override.
        let data = std::fs::read_to_string(&selected).unwrap().replace(
            &format!("{BASE}={}/", provider.origin),
            &format!("{BASE}=https://other.example"),
        );
        std::fs::write(&selected, data).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .env_clear()
            .env(CHILD, selected)
            .env(BASE, &provider.origin)
            .env(
                "SSL_CERT_FILE",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/postgres-tls/ca.pem"
                ),
            )
            .env("HTTPS_PROXY", &proxy_url)
            .arg("--exact")
            .arg("outbound::live::tests::two_deployments_one_binary_no_ambient_proxy");
        let (result, ()) = tokio::join!(
            tokio::task::spawn_blocking(move || child.status().unwrap()),
            async {
                let exchange = provider.next().await;
                assert!(
                    exchange
                        .request
                        .contains(&format!("authorization: Bearer {token}\r\n"))
                );
                assert!(exchange.request.starts_with("POST /quotes HTTP/1.1\r\n"));
                exchange.json(200, "{}").await;
            }
        );
        assert!(result.unwrap().success());
    }
    assert_eq!((staging.count(), production.count()), (1, 1));
    assert!(futures_util::FutureExt::now_or_never(proxy.accept()).is_none());
}

#[cfg(feature = "local-persistence")]
mod recovery {
    use super::*;
    use crate::{
        RetryPolicy,
        compiled_graph::{GraphDefinition, GraphLink, GraphNode, GraphNodeKind, IntoExecutables},
        fixture::Fixture,
        outbound::{Http, Transport},
        runtime::{Engine, Instance, LocalStore, Registry},
    };
    use serde_json::{Value, json};
    use std::sync::Arc;

    mod quote {
        include!("../../../tests/fixtures/quote.rs");
    }

    fn retry() -> RetryPolicy {
        RetryPolicy {
            max_retries: 2,
            retry_for: Duration::from_secs(30),
            retry_delay: Duration::from_millis(100),
            backoff: "exponential",
        }
    }
    fn shipping() -> GraphDefinition<Fixture> {
        let mut graph = quote::graph();
        graph.retry = Some(retry());
        let GraphNodeKind::Http(call) = &mut graph.nodes[1].kind else {
            panic!()
        };
        call.service = BEARER;
        call.prepare = |_, _, _| {
            let mut request = attempt(BEARER, true).request;
            request.peer = "quote";
            request.retry = Some(retry());
            Ok(request)
        };
        graph
    }
    fn worker(graph: GraphDefinition<Fixture>, db: &LocalStore, transport: Transport) -> Engine {
        let mut scopes = vec![graph].executables();
        scopes[0].scope.install(transport);
        Engine::new(Registry::new(scopes).unwrap(), db.clone(), 1).unwrap()
    }

    #[tokio::test]
    async fn deadline_during_reservation_prevents_first_send() {
        let provider = Provider::start().await;
        let transport = Transport::Live(Arc::new(live(&provider.origin, BEARER)));
        let graph = shipping();
        let input = json!({});
        let mut state = graph.checkpoint(&input).unwrap();
        let id = graph.ready_activations(&state)[0].0;
        let ticket = graph
            .reserve_http(&input, &mut state, id, "late", &transport)
            .unwrap()
            .unwrap();
        ticket.send(Some(crate::store::now_ms())).await.unwrap();
        assert_eq!(provider.count(), 0);
    }

    #[tokio::test]
    async fn storage_delay_cannot_extend_the_retry_window() {
        let provider = Provider::start().await;
        let transport = Transport::Live(Arc::new(live(&provider.origin, BEARER)));
        let mut graph = shipping();
        let GraphNodeKind::Http(call) = &mut graph.nodes[1].kind else {
            panic!()
        };
        call.prepare = |_, _, _| {
            let mut request = attempt(BEARER, true).request;
            request.peer = "quote";
            request.retry = Some(RetryPolicy {
                retry_delay: Duration::from_millis(1),
                retry_for: Duration::from_millis(300),
                ..retry()
            });
            Ok(request)
        };
        let input = json!({});
        let mut state = graph.checkpoint(&input).unwrap();
        let id = graph.ready_activations(&state)[0].0;
        let reserve = |state: &mut _| {
            graph
                .reserve_http(&input, state, id, "delayed", &transport)
                .unwrap()
        };
        drop(reserve(&mut state).unwrap());
        assert!(reserve(&mut state).is_none());
        tokio::time::sleep(Duration::from_millis(10)).await;
        let retry = reserve(&mut state).unwrap();
        tokio::time::sleep(Duration::from_millis(310)).await;
        let result = retry.send(None).await.unwrap();
        assert_eq!(provider.count(), 0);
        graph
            .accept_http(&input, &mut state, id, "delayed", &transport, result)
            .unwrap();
        assert_eq!(
            state.outcome().unwrap(),
            &json!({"reason":"connection","status":null})
        );
    }

    #[tokio::test]
    async fn one_permit_is_shared_and_uncommitted_outputs_cannot_dispatch() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let files = Files::new();
        let mut provider = Provider::start().await;
        let transport = Transport::Live(Arc::new(live(&provider.origin, BEARER)));
        let store = LocalStore::open(&files.0.join("capacity.db"))
            .await
            .unwrap();
        let mut graph = shipping();
        let GraphNodeKind::Http(call) = &mut graph.nodes[1].kind else {
            panic!()
        };
        call.prepare = |_, _, _| {
            let mut request = attempt(BEARER, true).request;
            request.peer = "quote";
            request.retry = Some(RetryPolicy {
                retry_delay: Duration::from_secs(2),
                ..retry()
            });
            Ok(request)
        };
        let completed = Arc::new(AtomicUsize::new(0));
        let count = completed.clone();
        graph.links[1].target = "publish";
        graph.links[1].value = None;
        graph.nodes.push(GraphNode::<Fixture> {
            name: "publish",
            kind: GraphNodeKind::Task(Arc::new(
                move |_, fields: &std::collections::HashMap<String, Value>| {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(fields["quote"].clone())
                },
            )),
        });
        graph.links.push(GraphLink::<Fixture> {
            source: "publish",
            target: "done",
            value: Some(Arc::new(|_, fields: &std::collections::HashMap<String, Value>| Ok(fields["publish"].clone()))),
            condition: None,
            fallback: false,
            label: None,
        });
        let engine = worker(graph, &store, transport);
        let start = || engine.start("shipping", "1", "parcel", json!({}));
        let a = start().await.unwrap();
        let first = provider.next().await;
        let reservation = |saved: Instance| {
            let checkpoint = serde_json::to_value(saved.checkpoint).unwrap();
            checkpoint["ready"][0]["role"]["Http"]["Active"]["operation"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let key = reservation(store.get(&a).await.unwrap().unwrap());
        assert!(first.request.contains(&key));
        let b = start().await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), provider.next())
                .await
                .is_err()
        );
        first.json(503, "").await;
        let second = provider.next().await;
        assert!(
            second
                .request
                .contains(&reservation(store.get(&b).await.unwrap().unwrap()))
        );
        assert!(!second.request.contains(&key));
        // Losing the active row after the provider accepts the call causes
        // commit_checkpoint to reject B's response.
        store.finish(&b, "cancelled", None, None).await.unwrap();
        second.json(200, r#""discard""#).await;
        let retry = provider.next().await;
        assert!(retry.request.contains(&key));
        assert_eq!(completed.load(Ordering::SeqCst), 0);
        retry.json(200, r#""quoted""#).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while store.get(&a).await.unwrap().unwrap().status != "completed" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(completed.load(Ordering::SeqCst), 1);
        assert_eq!(provider.count(), 3);
    }

    #[tokio::test]
    async fn local_resume_respects_the_reserved_destination_and_rotates_tokens() {
        let files = Files::new();
        let mut provider = Provider::start().await;
        let second = Provider::start().await;
        let transport = Transport::Live(Arc::new(live(&provider.origin, BEARER)));
        let graph = shipping();
        let input = json!({"destination":"0800"});
        let mut state = graph.checkpoint(&input).unwrap();
        let activation = graph.ready_activations(&state)[0].0;
        let instance = "resume";
        let send = graph
            .reserve_http(&input, &mut state, activation, instance, &transport)
            .unwrap()
            .unwrap();
        let store = LocalStore::open(&files.0.join("shipping.db"))
            .await
            .unwrap();
        let mut saved = Instance::new(instance, "shipping", "1", "parcel", input);
        saved.checkpoint = Some(state.snapshot().unwrap());
        store.create(&saved).await.unwrap();
        store.begin_attempt(instance).await.unwrap();
        assert_eq!(provider.count(), 0);
        let sending = tokio::spawn(send.send(None));
        let exchange = provider.next().await;
        let first = exchange.request.clone();
        assert!(first.contains(SECRET));
        let durable = store.get(instance).await.unwrap().unwrap();
        let checkpoint = serde_json::to_value(&durable.checkpoint).unwrap();
        let key = checkpoint["ready"][0]["role"]["Http"]["Active"]["operation"]
            .as_str()
            .unwrap();
        assert!(first.contains(key));
        assert!(!checkpoint.to_string().contains(SECRET));
        assert!(!checkpoint.to_string().contains(&provider.origin));
        sending.abort();
        drop(exchange);
        let wrong = Transport::Live(Arc::new(live(&second.origin, BEARER)));
        let replacement = worker(shipping(), &store, wrong);
        assert!(
            replacement
                .recover()
                .await
                .unwrap_err()
                .contains("destination mismatch")
        );
        #[cfg(feature = "mock-http")]
        {
            let fake = Transport::Mock(Arc::new(crate::outbound::mock::Mock::new("[]").unwrap()));
            assert!(
                worker(shipping(), &store, fake)
                    .recover()
                    .await
                    .unwrap_err()
                    .contains("mismatch")
            );
        }
        let retained = store.get(instance).await.unwrap().unwrap();
        assert_eq!(retained.status, "running");
        assert_eq!(
            serde_json::to_value(retained.checkpoint).unwrap(),
            checkpoint
        );
        assert_eq!(second.count(), 0);
        let path = files.config(&provider.origin, "rotated-value");
        let env = Environment::load(Some(&path), [] as [(&str, &str); 0]).unwrap();
        let rotated = Transport::Live(Arc::new(Live::new(&[BEARER], &env, trusted()).unwrap()));
        let replacement = worker(shipping(), &store, rotated.clone());
        replacement.recover().await.unwrap();
        let second_send = provider.next().await;
        assert!(second_send.request.contains(key));
        assert!(second_send.request.contains("rotated-value"));
        assert_eq!(
            second_send.request.split_once("\r\n\r\n").unwrap().1,
            first.split_once("\r\n\r\n").unwrap().1
        );
        second_send.json(503, "private-body").await;

        // Capture exactly the committed wait before the retry becomes eligible.
        let waiting = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let row = store.get(instance).await.unwrap().unwrap();
                if row.status == "waiting" {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
        replacement.cancel(instance).await.unwrap();
        let wake = waiting.wake_at_ms.unwrap();
        let db = LocalStore::open(&files.0.join("resume.db")).await.unwrap();
        for field in ["eligible_ms", "observed_ms"] {
            let bad = LocalStore::open(&files.0.join(format!("{field}.db")))
                .await
                .unwrap();
            let mut malformed = waiting.clone();
            let mut raw = serde_json::to_value(&malformed.checkpoint).unwrap();
            let at = &mut raw["ready"][0]["role"]["Http"]["Active"]["phase"]["Waiting"][field];
            *at = json!(at.as_i64().unwrap() + 1);
            malformed.checkpoint = Some(serde_json::from_value(raw).unwrap());
            bad.create(&malformed).await.unwrap();
            let replacement = worker(shipping(), &bad, rotated.clone());
            assert!(
                replacement
                    .recover()
                    .await
                    .unwrap_err()
                    .contains("mismatch")
            );
            assert_eq!(bad.get(instance).await.unwrap().unwrap().status, "waiting");
            assert_eq!(provider.count(), 2);
        }
        db.create(&waiting).await.unwrap();
        let last = worker(shipping(), &db, rotated);
        last.recover().await.unwrap();
        let exchange = provider.next().await;
        assert!(crate::store::now_ms() >= wake);
        assert!(exchange.request.contains(key));
        exchange.json(200, r#""quoted""#).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let row = db.get(instance).await.unwrap().unwrap();
                if row.status == "completed" {
                    assert_eq!(row.result, Some(json!("quoted")));
                    break;
                }
                assert_ne!(row.status, "failed", "{:?}", row.error);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(provider.count(), 3);
    }

    #[tokio::test]
    async fn local_reservation_before_first_send_never_replays_unsafe_post() {
        let files = Files::new();
        let provider = Provider::start().await;
        let transport = Transport::Live(Arc::new(live(&provider.origin, ANON)));
        let mut graph = quote::graph();
        graph.retry = Some(retry());
        let input = json!({"id":"case"});
        let mut state = graph.checkpoint(&input).unwrap();
        let id = graph.ready_activations(&state)[0].0;
        let ticket = graph
            .reserve_http(&input, &mut state, id, "case", &transport)
            .unwrap()
            .unwrap();
        let store = LocalStore::open(&files.0.join("restart.db")).await.unwrap();
        let mut saved = Instance::new("case", "shipping", "1", "parcel", input);
        saved.checkpoint = Some(state.snapshot().unwrap());
        store.create(&saved).await.unwrap();
        store.begin_attempt("case").await.unwrap();
        drop(ticket);
        let replacement = worker(graph, &store, transport);
        replacement.recover().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let item = store.get("case").await.unwrap().unwrap();
                if item.status == "completed" {
                    assert_eq!(
                        item.result,
                        Some(json!({"reason":"connection","status":null}))
                    );
                    break;
                }
                assert_ne!(item.status, "failed", "{:?}", item.error);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(provider.count(), 0);
    }
}
