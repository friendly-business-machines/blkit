use super::*;
use crate::environment::Environment;

const KEY: ServiceKey = ("support", "1", "triage");
const PUBLIC: &str = "https://api.openai.com";
const SECRET: &str = "sentinel-secret-token";
fn settings(origin: &str, backend: &str, extra: &[(&str, &str)]) -> Environment {
    let mut fields = vec![
        ("BLKIT_AI_ALLOWED_ORIGINS".to_owned(), origin),
        ("BLKIT_AI_TRIAGE_BACKEND".to_owned(), backend),
        ("BLKIT_AI_TRIAGE_MODEL".to_owned(), "synthetic-1"),
        ("BLKIT_AI_TRIAGE_ORIGIN".to_owned(), origin),
        ("BLKIT_AI_OTHER_KEY_FILE".to_owned(), "/do-not-read"),
    ];
    fields.extend(
        extra
            .iter()
            .map(|(field, value)| (format!("BLKIT_AI_TRIAGE_{field}"), *value)),
    );
    Environment::load(None, fields).unwrap()
}

fn check(env: &Environment) -> Result<Endpoint, String> {
    let mut configured = configure([KEY, KEY], env)?;
    assert_eq!(configured.len(), 1);
    Ok(configured.remove(&KEY).unwrap())
}

#[test]
fn explicit_overlay_and_scoped_services() {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(),format!("BLKIT_AI_ALLOWED_ORIGINS={PUBLIC}\nBLKIT_AI_TRIAGE_BACKEND=openai\nBLKIT_AI_TRIAGE_ORIGIN={PUBLIC}\nBLKIT_AI_TRIAGE_MODEL=previous\nBLKIT_AI_TRIAGE_KEY_ORIGIN={PUBLIC}\nBLKIT_AI_TRIAGE_KEY_FILE=unused\n")).unwrap();
    let token = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(token.path(), format!("{SECRET}\n")).unwrap();
    let load = |value| {
        Environment::load(
            Some(file.path()),
            [
                ("BLKIT_AI_TRIAGE_MODEL", value),
                ("BLKIT_AI_TRIAGE_KEY_FILE", token.path().to_str().unwrap()),
            ],
        )
        .unwrap()
    };
    let env = load("synthetic-2");
    let endpoint = check(&env).unwrap();
    assert_eq!(endpoint.binding.model, "synthetic-2");
    assert_eq!(
        endpoint.binding.destination,
        format!("{PUBLIC}/v1/responses")
    );
    assert!(check(&load("")).is_err());
    assert!(configure([KEY, ("other", "1", "triage")], &env).is_err());
    assert!(configure([KEY, ("support", "2", "triage")], &env).is_err());
    assert!(configure([KEY, ("support", "1", "other")], &env).is_err());
    assert!(
        configure(
            [],
            &Environment::load(None, [("BLKIT_AI_ALLOWED_ORIGINS", "invalid")]).unwrap()
        )
        .unwrap()
        .is_empty()
    );
    std::fs::write(token.path(), "sentinel-secret-token\nsecond line").unwrap();
    assert!(!check(&env).err().unwrap().contains(SECRET));
}

#[test]
fn reject_unsafe_or_incompatible_settings() {
    let custom = "https://model.internal";
    let local = "http://127.0.0.1:12345";
    let none = [("AUTH", "none")];
    for env in [
        settings(custom, "openai", &[]),
        settings(PUBLIC, "openai", &none),
        settings(PUBLIC, "openai", &[]),
        settings(custom, "unknown", &none),
        settings(
            local,
            "openai",
            &[
                ("AUTH", "bearer"),
                ("KEY_ORIGIN", local),
                ("KEY_FILE", SECRET),
            ],
        ),
        settings(custom, "openai", &[("AUTH", "none"), ("KEY_FILE", SECRET)]),
        settings(
            custom,
            "openai",
            &[("AUTH", "none"), ("KEY_ORIGIN", custom)],
        ),
        settings(
            custom,
            "openai",
            &[
                ("AUTH", "bearer"),
                ("KEY_ORIGIN", PUBLIC),
                ("KEY_FILE", SECRET),
            ],
        ),
        settings(custom, "openai", &[("AUTH", "none"), ("PROTOCOL", "auto")]),
        settings(
            custom,
            "openai",
            &[("AUTH", "none"), ("MODEL", "x/../evil?key")],
        ),
        settings(
            custom,
            "openai",
            &[("AUTH", "none"), ("UNSUPPORTED", SECRET)],
        ),
        settings(custom, "openai", &[("AUTH", "none"), ("ORIGIN", PUBLIC)]),
        settings(custom, "openai", &[("AUTH", "none"), ("MEDIA", "audio")]),
        settings("https://api.anthropic.com", "openai", &none),
    ] {
        let reason = check(&env).err().expect("startup must fail");
        assert!(!reason.contains(SECRET));
    }
    for origin in [
        "http://localhost:8000",
        "http://127.1",
        "http://0x7f000001",
        "http://10.1.1.1",
        "http://[::2]",
        "https://user:pass@host",
        "https://host/path",
        "https://host#part",
        "https://host?query",
        "https://host:0",
    ] {
        assert!(
            check(&settings(origin, "openai", &none)).is_err(),
            "{origin}"
        );
    }
    for origin in [local, "http://[::1]:12345", custom] {
        let ep = check(&settings(
            origin,
            "openai",
            &[("AUTH", "none"), ("PROTOCOL", "chat-completions")],
        ))
        .unwrap();
        assert_eq!(
            ep.binding.destination,
            format!("{origin}/v1/chat/completions")
        );
        assert!(ep.headers.is_empty());
    }
}

// The test connector resolves only the asserted deployment hostname to the simulator.
// Real clients use the platform trust store and normal DNS.
use crate::transport::https::Provider;
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
fn trusted() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots
        .add(
            CertificateDer::from_pem_slice(include_bytes!(
                "../../../tests/fixtures/inference-tls/ca.pem"
            ))
            .unwrap(),
        )
        .unwrap();
    roots
}

fn service(origin: &str, backend: &str, options: &[(&str, &str)]) -> Endpoint {
    let key = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(key.path(), SECRET).unwrap();
    let mut extra = vec![
        ("KEY_ORIGIN", origin),
        ("KEY_FILE", key.path().to_str().unwrap()),
    ];
    extra.extend_from_slice(options);
    check(&settings(origin, backend, &extra)).unwrap()
}

fn simulated(endpoint: Endpoint, server: &Provider, roots: RootCertStore) -> Live {
    let url = reqwest::Url::parse(&endpoint.binding.destination).unwrap();
    let host = url.host_str().unwrap();
    let port = server.origin.rsplit_once(':').unwrap().1.parse().unwrap();
    let client = crate::transport::client_builder(roots, true)
        .unwrap()
        .resolve(host, std::net::SocketAddr::from(([127, 0, 0, 1], port)))
        .build()
        .unwrap();
    Live { endpoint, client }
}

#[tokio::test]
async fn transport_enforces_hostname_trust_and_no_replays() {
    let mut server = Provider::inference().await;
    for (origin, roots) in [
        (PUBLIC, RootCertStore::empty()),
        ("https://wrong.test", trusted()),
    ] {
        let client = simulated(
            service(origin, "openai", &[("AUTH", "bearer")]),
            &server,
            roots,
        );
        assert_eq!(client.submit(vec![]).await.reason, Some(Reason::Connection));
    }
    assert_eq!(server.count(), 0);
    let mut client = simulated(service(PUBLIC, "openai", &[]), &server, trusted());
    client.endpoint.binding.max_response = 8;
    client.endpoint.binding.max_request = 4;
    assert_eq!(
        client.submit(vec![0; 5]).await.reason,
        Some(Reason::RequestLimit)
    );
    assert_eq!(server.count(), 0);
    for (response, expected) in [
        (
            "HTTP/1.1 307 Redirect\r\nLocation: https://api.openai.com/v1/responses\r\nContent-Length: 0\r\n\r\n",
            Reason::Rejected,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n12345\r\n4\r\n6789\r\n0\r\n\r\n",
            Reason::ResponseLimit,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n",
            Reason::ResponseLimit,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 0\r\n\r\n",
            Reason::InvalidResponse,
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\nx",
            Reason::Interrupted,
        ),
        ("", Reason::Interrupted),
    ] {
        let before = server.count();
        let (reply, ()) = tokio::join!(client.submit(b"{}".to_vec()), async {
            let mut event = server.next().await;
            assert!(event.request.contains("host: api.openai.com\r\n"));
            assert!(
                event
                    .request
                    .contains("authorization: Bearer sentinel-secret-token\r\n")
            );
            if !response.is_empty() {
                event.write(response.as_bytes()).await;
            }
        });
        assert_eq!(reply.reason, Some(expected));
        assert_eq!(server.count(), before + 1);
    }
}

#[test]
fn guide_settings_are_executable() {
    let docs = include_str!("../../../../../docs/users/providers.md");
    let samples = docs
        .split("```dotenv\n")
        .skip(1)
        .map(|s| s.split_once("```").unwrap().0)
        .collect::<Vec<_>>();
    assert_eq!(samples.len(), 2);
    let key = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(key.path(), SECRET).unwrap();
    for (sample, protocol) in samples
        .into_iter()
        .zip([Protocol::Responses, Protocol::Chat])
    {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            sample.replace("/run/secrets/triage-openai", key.path().to_str().unwrap()),
        )
        .unwrap();
        let env =
            Environment::load(Some(file.path()), [("OPENAI_API_KEY", "ignored-sentinel")]).unwrap();
        let ep = check(&env).unwrap();
        assert_eq!(ep.protocol, protocol);
        assert_eq!(ep.headers.is_empty(), protocol == Protocol::Chat);
    }
}

mod wire;

mod enterprise;
