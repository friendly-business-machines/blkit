//! Exercise real claim and checkpoint writes with a controlled TLS peer.
use super::{
    DistributedControl, DistributedWorker, GraphDefinition, GraphLink, GraphNode, GraphNodeKind,
    PostgresStore, RetryPolicy, fixture::Fixture, postgres_fixture,
};
use blkit_core::outbound::{Http, Request, Service, decode, with_live};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use testcontainers_modules::{
    postgres::Postgres,
    testcontainers::{ImageExt, runners::AsyncRunner},
};

#[path = "../../../../crates/blkit-core/tests/fixtures/https.rs"]
mod https;

const CARRIER: Service = Service {
    name: "carrier",
    bearer: false,
};

fn retry(delay: u64, window: u64) -> RetryPolicy {
    RetryPolicy {
        max_retries: 1,
        retry_delay: Duration::from_millis(delay),
        retry_for: Duration::from_millis(window),
        backoff: "exponential",
    }
}

impl blkit_core::compiled_graph::Producer<Fixture> for Value {
    const NODE: &'static str = "quote";
}

fn graph<const PROVIDER: bool, const WINDOW: u64>(name: &'static str) -> GraphDefinition<Fixture> {
    let call = Http::<Fixture>::bind::<Value>(
        CARRIER,
        |input, _, _| {
            Ok(Request {
                service: CARRIER,
                path: "/quotes",
                query: String::new(),
                body: Some(serde_json::to_vec(input).unwrap()),
                provider: PROVIDER,
                timeout: Duration::from_secs(10),
                retry: PROVIDER.then(|| retry(50, WINDOW)),
                namespace: "shipping",
                version: "1",
                peer: "quote",
                inputs: Value::Null,
            })
        },
        |bytes| decode::<String>(bytes).map(Value::String),
        |reason, status| json!({"reason":reason,"status":status}),
    );
    let link = |source, target, label| GraphLink::<Fixture> {
        source,
        target,
        label,
        condition: None,
        fallback: false,
        value: if source == "quote" {
            Some(Arc::new(move |_, fields| {
                let output = fields["quote"].clone();
                Ok(if let Some(route) = label {
                    json!({"route":route,"error":output})
                } else {
                    output
                })
            }))
        } else {
            None
        },
    };
    GraphDefinition {
        namespace: "shipping",
        version: "1",
        name,
        decode_input: Box::new(Ok),
        retry: (name != "no_process_retry").then(|| retry(150, 30_000)),
        deadline: None,
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "quote",
                kind: GraphNodeKind::Http(call),
            },
            GraphNode {
                name: "done",
                kind: GraphNodeKind::End,
            },
            GraphNode {
                name: "rejected",
                kind: GraphNodeKind::End,
            },
            GraphNode {
                name: "reconcile",
                kind: GraphNodeKind::End,
            },
        ],
        links: vec![
            link("start", "quote", None),
            link("quote", "done", None),
            link("quote", "rejected", Some("http_failure")),
            link("quote", "reconcile", Some("uncertain")),
        ],
    }
}

async fn worker(store: &PostgresStore, name: &str, origin: &str) -> DistributedWorker {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        file.path(),
        format!("BLKIT_HTTP_ALLOWED_ORIGINS={origin}\nBLKIT_HTTP_CARRIER_BASE_URL={origin}\n"),
    )
    .unwrap();
    let graphs = with_live(
        vec![
            graph::<false, 0>("before_send"),
            graph::<false, 0>("plain"),
            graph::<true, 30_000>("no_process_retry"),
            graph::<true, 30_000>("wrong_origin"),
            graph::<true, 30_000>("committed"),
            graph::<true, 100>("window"),
            graph::<true, 30_000>("replay"),
        ],
        Some(file.path()),
    )
    .unwrap();
    let worker = DistributedWorker::new(store.clone(), name, graphs, 1, 10_000).unwrap();
    worker.advertise().await.unwrap();
    worker
}

// Poll the normal worker so both process retry and HTTP backoff use the database clock.
async fn run_next(worker: &DistributedWorker) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while worker.run_once().await.unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("expected an eligible claim");
}

async fn checkpoint(store: &PostgresStore, id: &str) -> Value {
    serde_json::to_value(
        store
            .get(id)
            .await
            .unwrap()
            .unwrap()
            .instance
            .checkpoint
            .unwrap(),
    )
    .unwrap()
}

async fn assert_stale_writes(
    store: &PostgresStore,
    id: &str,
    generation: i64,
    original: &super::GraphCheckpoint,
) {
    assert!(
        !store
            .commit_checkpoint(id, "first", generation, original)
            .await
            .unwrap()
    );
    assert!(
        !store
            .finish_owned(
                id,
                "first",
                generation,
                "completed",
                Some(json!("stale")),
                None,
                None
            )
            .await
            .unwrap()
    );
}

fn intent(checkpoint: &Value) -> &Value {
    &checkpoint["ready"][0]["role"]["Http"]["Active"]
}

fn operation(request: &str) -> &str {
    request
        .lines()
        .find_map(|line| line.strip_prefix("idempotency-key: "))
        .unwrap()
}

#[tokio::test]
async fn postgres_http_takeover() {
    // Keep test trust local to a single re-executed test, including in parallel suites.
    const CHILD: &str = "BLKIT_POSTGRES_HTTP_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("http_handoff::postgres_http_takeover")
            .env(CHILD, "1")
            .env(
                "SSL_CERT_FILE",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../crates/blkit-core/tests/fixtures/postgres-tls/ca.pem"
                ),
            )
            .env_remove("SSL_CERT_DIR")
            .env_remove("BLKIT_HTTP_ALLOWED_ORIGINS")
            .env_remove("BLKIT_HTTP_CARRIER_BASE_URL")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }

    let node = Postgres::default()
        .with_tag("17.6-alpine")
        .start()
        .await
        .unwrap();
    let host = std::env::var("BLKIT_TESTCONTAINERS_HOST")
        .unwrap_or(node.get_host().await.unwrap().to_string());
    let url = format!(
        "postgres://postgres:postgres@{host}:{}/postgres",
        node.get_host_port_ipv4(5432).await.unwrap()
    );
    postgres_fixture::prepare_fresh_database_url(&url).await;
    let store =
        PostgresStore::connect_with_options(&url, 4, &postgres_fixture::plaintext_options())
            .await
            .unwrap();
    let control = DistributedControl::new(store.clone());
    let (db, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(async move { connection.await.unwrap() });
    // Simulate a persisted reservation whose acknowledgement is lost (zero rows
    // returned), and separately expire the lease just after a successful route.
    db.batch_execute(
        r#"
        CREATE FUNCTION cut_http_claim() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            IF NEW.process = 'before_send' AND
                NEW.checkpoint::jsonb #>> '{ready,0,role,Http,Active,phase}' = 'Reserved' THEN
                UPDATE instances SET checkpoint=NEW.checkpoint, lease_until=0 WHERE id=NEW.id;
                RETURN NULL;
            ELSIF NEW.process = 'committed' AND
                NEW.checkpoint::jsonb #>> '{completed,quote}' = 'quoted' THEN
                NEW.lease_until := 0;
            END IF;
            RETURN NEW;
        END $$;
        CREATE TRIGGER cut_http_claim BEFORE UPDATE OF checkpoint ON instances
        FOR EACH ROW WHEN (pg_trigger_depth() = 0 AND OLD.generation = 1)
        EXECUTE FUNCTION cut_http_claim();
    "#,
    )
    .await
    .unwrap();
    let mut provider = https::Provider::start().await;
    let other = https::Provider::start().await;
    let first = worker(&store, "first", &provider.origin).await;
    let second = worker(&store, "second", &provider.origin).await;
    let moved = worker(&store, "moved", &other.origin).await;

    let mut effects = HashMap::new();
    for (scenario, process) in [
        ("before_send", "before_send"),
        ("plain", "plain"),
        ("committed", "committed"),
        ("no_process_retry", "no_process_retry"),
        ("wrong_origin", "wrong_origin"),
        ("window", "window"),
        ("replay", "replay"),
        ("exhausted", "replay"),
    ] {
        let id = control
            .start("shipping", "1", process, json!({"id":"0800"}))
            .await
            .unwrap();
        let count = provider.count();
        let ((), held) = tokio::join!(run_next(&first), async {
            if scenario == "before_send" {
                return None;
            }
            let request = provider.next().await;
            let saved = checkpoint(&store, &id).await;
            let current = intent(&saved);
            assert_eq!(current["phase"], "Reserved");
            assert_eq!(current["ordinal"], 1);
            assert!(request.request.ends_with(r#"{"id":"0800"}"#));
            if scenario == "plain" {
                assert!(!request.request.contains("idempotency-key:"));
            } else {
                let key = operation(&request.request);
                assert_eq!(current["operation"], key);
                assert!(
                    effects
                        .insert(key.to_owned(), request.request.clone())
                        .is_none(),
                    "different activations must use different keys"
                );
            }
            if scenario == "committed" {
                request.json(200, r#""quoted""#).await;
                return None;
            }
            // The request has been accepted, but the former owner must never
            // publish the reply after this point. Hold the connection open.
            assert_eq!(db.execute(
                "UPDATE instances SET lease_until=0 WHERE id=$1 AND owner_id='first' AND generation=1",
                &[&id],
            ).await.unwrap(),1);
            Some(request)
        });
        let previous = store.get(&id).await.unwrap().unwrap();
        let original = previous.instance.checkpoint.as_ref().unwrap();
        let saved = serde_json::to_value(original).unwrap();
        if scenario == "committed" {
            assert_eq!(saved["completed"]["quote"], "quoted");
        } else {
            assert_eq!(intent(&saved)["phase"], "Reserved");
            assert_eq!(intent(&saved)["ordinal"], 1);
        }
        assert_eq!(previous.generation, 1);
        assert_eq!(
            provider.count() - count,
            usize::from(scenario != "before_send")
        );
        if previous.instance.status == "running" {
            assert_eq!(control.reconcile_once().await.unwrap(), 1);
        }
        assert_stale_writes(&store, &id, previous.generation, original).await;
        let new_count = provider.count();
        if scenario == "no_process_retry" {
            assert_eq!(second.run_once().await.unwrap(), 0);
            let failed = store.get(&id).await.unwrap().unwrap();
            assert_eq!(failed.instance.status, "failed");
            assert_eq!(failed.instance.attempt, 1);
            assert_eq!(
                failed.instance.error.as_deref(),
                Some("owner lease expired")
            );
            assert_eq!(checkpoint(&store, &id).await, saved);
            assert_eq!(provider.count(), new_count);
            continue;
        }

        if scenario == "wrong_origin" {
            run_next(&moved).await;
            let rejected = store.get(&id).await.unwrap().unwrap();
            assert_eq!(rejected.instance.status, "failed");
            assert_eq!(
                rejected.instance.error.as_deref(),
                Some("HTTP reservation or destination mismatch")
            );
            assert_eq!(checkpoint(&store, &id).await, saved);
            assert_eq!(other.count(), 0);
            assert_eq!(provider.count(), new_count);
            continue;
        }

        run_next(&second).await;
        assert_eq!(provider.count(), new_count);
        let replay = matches!(scenario, "replay" | "exhausted");
        if replay {
            let waiting = store.get(&id).await.unwrap().unwrap();
            assert_eq!(waiting.instance.status, "waiting");
            assert_eq!(waiting.instance.attempt, 2);
            assert_eq!(waiting.owner_id, None);
            let backoff = checkpoint(&store, &id).await;
            let delay = &intent(&backoff)["phase"]["Waiting"];
            let wake = delay["eligible_ms"].as_i64().unwrap();
            assert_eq!(wake, delay["observed_ms"].as_i64().unwrap() + 50);
            assert_eq!(waiting.instance.wake_at_ms, Some(wake));
            let before = effects.len();
            // Reclaim once with the same worker ID as the stale owner. A
            // different generation must suffice to fence its previous writes.
            let (replacement, owner) = if scenario == "replay" {
                (&second, "second")
            } else {
                (&first, "first")
            };
            let ((), ()) = tokio::join!(run_next(replacement), async {
                let retry = provider.next().await;
                let claim = store.get(&id).await.unwrap().unwrap();
                assert_eq!(claim.owner_id.as_deref(), Some(owner));
                assert!(claim.generation > previous.generation);
                let resumed = checkpoint(&store, &id).await;
                let current = intent(&resumed);
                assert_eq!(current["ordinal"], 2);
                assert_eq!(current["first_ms"], intent(&saved)["first_ms"]);
                assert!(current["reserved_ms"].as_i64().unwrap() >= wake);
                assert_eq!(current["operation"], intent(&saved)["operation"]);
                let key = operation(&retry.request);
                assert_eq!(current["operation"], key);
                let once = effects
                    .entry(key.to_owned())
                    .or_insert_with(|| retry.request.clone());
                assert_eq!(*once, retry.request);
                // The replacement owns the claim while the old generation's
                // reservation and result writes are both rejected.
                assert_stale_writes(&store, &id, previous.generation, original).await;
                assert_eq!(checkpoint(&store, &id).await, resumed);
                if scenario == "exhausted" {
                    retry.json(503, "{}").await;
                } else {
                    retry.json(200, r#""quoted""#).await;
                }
            });
            assert_eq!(
                effects.len(),
                before,
                "the provider must apply exactly one effect per key"
            );
        }
        drop(held);
        let completed = store.get(&id).await.unwrap().unwrap();
        assert_eq!(
            completed.instance.status, "completed",
            "{scenario}: {:?}",
            completed.instance.error
        );
        assert_eq!(completed.instance.attempt, 2);
        let expected = match scenario {
            "replay" | "committed" => json!("quoted"),
            "exhausted" => {
                json!({"route":"uncertain","error":{"reason":"http_status","status":503}})
            }
            _ => json!({"route":"uncertain","error":{"reason":"connection","status":null}}),
        };
        assert_eq!(completed.instance.result, Some(expected), "{scenario}");
        assert_eq!(second.run_once().await.unwrap(), 0);
        assert_eq!(provider.count() - new_count, usize::from(replay));
    }
}
