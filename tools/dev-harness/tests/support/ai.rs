use super::{
    DistributedControl, DistributedWorker, GraphDefinition, GraphLink, GraphNode, GraphNodeKind,
    PostgresStore, fixture::Fixture, postgres_fixture,
};
use blkit_core::{
    attachment_reader::AttachmentReader,
    attachment_store::{AttachmentRole, AttachmentStore},
    compiled_graph::Producer,
    inference::Rendered,
    inference::{
        Bound, Contract, Inference,
        worker::{Adapter, Binding, CloudIdentity, Registry, Reply, Request, Usage},
    },
};
use serde_json::{Value, json};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use testcontainers_modules::{
    postgres::Postgres,
    testcontainers::{ImageExt, runners::AsyncRunner},
};

#[path = "../../../test-support/inference.rs"]
mod deployment;
#[path = "../../../../crates/blkit-core/tests/fixtures/inference.rs"]
mod example;

#[derive(Default)]
struct Provider {
    count: AtomicUsize,
    called: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

struct BoundProvider(Arc<Provider>, (Binding, Option<CloudIdentity>));
impl Adapter for BoundProvider {
    fn binding(&self) -> Binding {
        self.1.0.clone()
    }
    fn cloud_identity(&self) -> Option<&CloudIdentity> {
        self.1.1.as_ref()
    }
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Reply> + Send + '_>> {
        Box::pin(async move {
            self.0.count.fetch_add(1, Ordering::SeqCst);
            if request.values["message"] != "commit" {
                self.0.called.notify_one();
                self.0.release.notified().await;
            }
            let mut reply = Reply::completed(br#"{"result":"done"}"#.to_vec());
            reply.usage = Usage {
                input: Some(7),
                output: Some(1),
            };
            reply
        })
    }
}

async fn run(worker: &DistributedWorker) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while worker.run_once().await.unwrap() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn postgres_ai_takeover() {
    // Configure the existing S3 simulator in a private child environment.
    if std::env::var_os("BLKIT_TEST_AI_S3").is_none() {
        let (_cloud, endpoint) = super::seaweed::start().await;
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        super::seaweed::configure(&mut command, &endpoint);
        let output = command
            .env("BLKIT_TEST_AI_S3", "1")
            .args(["--exact", "ai_handoff::postgres_ai_takeover", "--nocapture"])
            .output()
            .unwrap();
        let logs = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{logs} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(logs.contains("AI inference committed"));
        assert!(
            !logs.contains("private done")
                && !logs.contains("sentinel")
                && !logs.contains("EXAMPLEACCESSKEY")
                && !logs.contains("blkit/generated/")
                && !logs.contains("Describe the message")
        );
        return;
    }
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();
    let objects = AttachmentStore::remote_from_env(AttachmentRole::Worker)
        .await
        .unwrap();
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
    db.batch_execute(r#"
    CREATE FUNCTION cut_ai_claim() RETURNS trigger LANGUAGE plpgsql AS $$
    BEGIN
        IF NEW.process = 'before_send' AND NEW.checkpoint::jsonb #> '{ready,0,role,Ai,Reserved}' IS NOT NULL THEN
            UPDATE instances SET checkpoint=NEW.checkpoint,lease_until=0 WHERE id=NEW.id;
            RETURN NULL;
        ELSIF NEW.process = 'commit' AND NEW.checkpoint::jsonb #>> '{completed,analyse}' = 'done' THEN
            NEW.lease_until := 0;
        END IF;
        RETURN NEW;
    END $$;
    CREATE TRIGGER cut_ai_claim BEFORE UPDATE OF checkpoint ON instances
    FOR EACH ROW WHEN (pg_trigger_depth() = 0 AND OLD.generation = 1)
    EXECUTE FUNCTION cut_ai_claim();
    "#).await.unwrap();
    let adapter = Arc::new(Provider::default());
    let scenarios = ["before_send", "during", "cancel", "commit"];
    let worker = async |name: &str, binding: &str| {
        let mut registry = Registry::default()
            .with_reader(AttachmentReader::remote(store.clone(), objects.clone()));
        let source = example::graph();
        let GraphNodeKind::Ai(call) = &source.nodes[1].kind else {
            panic!()
        };
        let identity = deployment::deployment(vec![example::graph()], call.contract(), binding);
        registry
            .insert(
                ("demo", "1", "analysis"),
                Arc::new(BoundProvider(adapter.clone(), identity)),
            )
            .unwrap();
        let graphs = scenarios
            .iter()
            .map(|&name| {
                let mut graph = example::graph();
                graph.name = name;
                let GraphNodeKind::Ai(original) = &graph.nodes[1].kind else {
                    panic!()
                };
                graph.nodes[1].kind =
                    GraphNodeKind::Ai(Inference::<Fixture>::bind::<example::Analyse, String>(
                        Contract {
                            produces_files: true,
                            ..*original.contract()
                        },
                        |input, _| {
                            Ok(Bound {
                                values: json!({"message":input["message"]}),
                                files: vec![],
                            })
                        },
                        |text| {
                            Ok(vec![Rendered {
                                port: "report",
                                media: "text/plain",
                                bytes: format!("private {text}").into_bytes(),
                            }])
                        },
                        |text, files| {
                            assert_eq!(files.len(), 1);
                            Ok(example::Analyse(text))
                        },
                        |reason, _| example::Analyse(reason.into()),
                    ));
                graph.retry = Some(blkit_core::RetryPolicy {
                    max_retries: 2,
                    retry_delay: Duration::from_millis(20),
                    retry_for: Duration::from_secs(60),
                    backoff: "exponential",
                });
                graph
            })
            .collect::<Vec<_>>();
        DistributedWorker::new(
            store.clone(),
            name,
            registry.install(graphs).await.unwrap(),
            1,
            10000,
        )
        .unwrap()
    };
    for (index, (scenario, old, new)) in [
        ("during", "azure", "deployment"),
        ("during", "azure", "azure_rotation"),
        ("during", "bedrock", "region"),
        ("during", "bedrock", "aws_rotation"),
    ]
    .into_iter()
    .chain(scenarios.map(|scenario| (scenario, "original", "backend")))
    .enumerate()
    {
        let owner = format!("first-{index}");
        let first = worker(&owner, old).await;
        let second = worker(&format!("second-{index}"), new).await;
        first.advertise().await.unwrap();
        second.advertise().await.unwrap();
        let id = control
            .start("demo", "1", scenario, json!({"message":scenario}))
            .await
            .unwrap();
        let count = adapter.count.load(Ordering::SeqCst);
        if matches!(scenario, "during" | "cancel") {
            tokio::join!(run(&first), async {
                tokio::time::timeout(Duration::from_secs(10), adapter.called.notified())
                    .await
                    .unwrap();
                if scenario == "cancel" {
                    control.cancel(&id).await.unwrap();
                } else {
                    assert_eq!(db.execute("UPDATE instances SET lease_until=0 WHERE id=$1 AND owner_id=$2 AND generation=1",&[&id,&owner]).await.unwrap(),1);
                }
                adapter.release.notify_one();
            });
        } else {
            run(&first).await;
        }
        let stale = store.get(&id).await.unwrap().unwrap();
        if stale.instance.status == "running" || stale.instance.status == "cancelling" {
            control.reconcile_once().await.unwrap();
        }
        assert!(
            !store
                .commit_checkpoint(
                    &id,
                    &owner,
                    stale.generation,
                    stale.instance.checkpoint.as_ref().unwrap()
                )
                .await
                .unwrap()
        );
        if scenario != "cancel" {
            run(&second).await;
        }
        let mut listing = objects.object_store().list(None);
        let mut object_count = 0;
        while let Some(item) = std::future::poll_fn(|cx| listing.as_mut().poll_next(cx)).await {
            assert!(
                item.unwrap()
                    .location
                    .as_ref()
                    .starts_with("blkit/generated/")
            );
            object_count += 1;
        }
        assert_eq!(
            object_count,
            usize::from(scenario == "commit"),
            "private objects left after {scenario}"
        );
        let final_state = store.get(&id).await.unwrap().unwrap().instance;
        let saved = serde_json::to_value(&final_state.checkpoint).unwrap();
        assert!(
            !saved.to_string().contains("private done")
                && !saved.to_string().contains("blkit/generated/")
        );
        if scenario == "commit" {
            use tower::ServiceExt;
            let app = super::router_distributed(Arc::new(DistributedControl::new(store.clone())));
            for suffix in ["", "/events"] {
                let response = app
                    .clone()
                    .oneshot(
                        super::Request::get(format!("/instances/{id}{suffix}"))
                            .body(super::Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert!(response.status().is_success());
                let value = if suffix.is_empty() {
                    serde_json::from_slice(
                        &super::to_bytes(response.into_body(), 65536).await.unwrap(),
                    )
                    .unwrap()
                } else {
                    super::remote_sse_event(&mut response.into_body()).await.1
                };
                let text = value.to_string();
                assert!(text.contains("completed"));
                for private in [
                    "private done",
                    "blkit/generated/",
                    "checkpoint",
                    "Describe the message",
                ] {
                    assert!(!text.contains(private));
                }
            }
        }
        if scenario == "cancel" {
            assert_eq!(final_state.status, "cancelled");
            assert!(final_state.result.is_none());
        } else {
            assert_eq!(
                final_state.status, "completed",
                "{scenario} {:?}",
                final_state.error
            );
            assert_eq!(
                final_state.result,
                Some(json!(if scenario == "commit" {
                    "done"
                } else {
                    "interrupted"
                }))
            );
        }
        if scenario == "commit" {
            assert_eq!(saved["inference"].as_object().unwrap().len(), 1);
            assert_eq!(
                saved["inference"]["1"]["usage"],
                json!({"input":7,"output":1})
            );
        } else {
            assert!(saved["inference"].is_null())
        }
        assert_eq!(
            adapter.count.load(Ordering::SeqCst) - count,
            usize::from(scenario != "before_send")
        );
    }
}
