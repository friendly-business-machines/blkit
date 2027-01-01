#![cfg(all(feature = "worker", feature = "local-persistence"))]

#[path = "../../../tools/test-support/graph.rs"]
mod fixture;
use blkit_core::{
    compiled_graph::{GraphDefinition, GraphLink, GraphNode, GraphNodeKind},
    outbound::{Http, Request, Service},
    runtime::Registry,
};
use fixture::Fixture;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

#[path = "fixtures/quote.rs"]
mod quote;
use quote::*;
#[test]
fn unsupervised_worker_cannot_take_http_work() {
    let graph = graph();
    let input = json!({"weight":"1"});
    let mut state = graph.checkpoint(&input).unwrap();
    assert!(
        graph
            .run(&input, &mut state)
            .unwrap_err()
            .contains("durable")
    );
    assert!(Registry::new(vec![graph]).is_err());
}

#[cfg(feature = "mock-http")]
mod offline {
    use super::*;
    use blkit_core::{
        RetryPolicy,
        outbound::{mock::Mock, with_mock},
        runtime::{Engine, Instance, LocalStore},
    };

    fn policy() -> RetryPolicy {
        RetryPolicy {
            max_retries: 2,
            retry_delay: Duration::from_millis(30),
            retry_for: Duration::from_secs(8),
            backoff: "exponential",
        }
    }
    fn instance_script(events: Vec<Value>) -> Arc<Mock> {
        Arc::new(Mock::new(&json!([{"peer":["shipping","1","quote"],"location":"carrier.mock.bl:1","when":{"id":"0800"},"events":events}]).to_string()).unwrap())
    }
    fn response(status: u16, body: &str) -> Value {
        json!({"delay_ms":0,"result":{"respond":{"status":status,"body":body}}})
    }
    fn retry_graph() -> GraphDefinition<Fixture> {
        let mut graph = graph();
        graph.retry = Some(policy());
        graph.nodes[1].kind = GraphNodeKind::Http(Http::<Fixture>::bind::<Value>(
            CARRIER,
            |input, _, mock| {
                Ok(Request {
                    service: CARRIER,
                    path: "/quotes",
                    query: String::new(),
                    body: Some(serde_json::to_vec(input).unwrap()),
                    provider: true,
                    timeout: Duration::from_secs(2),
                    retry: Some(policy()),
                    namespace: "shipping",
                    version: "1",
                    peer: "quote",
                    inputs: if mock { input.clone() } else { Value::Null },
                })
            },
            |bytes| blkit_core::outbound::decode::<String>(bytes).map(Value::String),
            |reason, status| json!({"reason":reason,"status":status}),
        ));
        graph
    }
    async fn store() -> (tempfile::TempDir, LocalStore) {
        let dir = tempfile::tempdir().unwrap();
        let db = LocalStore::open(&dir.path().join("local.db"))
            .await
            .unwrap();
        (dir, db)
    }
    fn engine(graph: GraphDefinition<Fixture>, store: &LocalStore, mock: Arc<Mock>) -> Engine {
        Engine::new(
            Registry::new(with_mock(vec![graph], mock)).unwrap(),
            store.clone(),
            1,
        )
        .unwrap()
    }
    async fn wait(store: &LocalStore, id: &str, ready: impl Fn(&Instance) -> bool) -> Instance {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let item = store.get(id).await.unwrap().unwrap();
                if ready(&item) {
                    return item;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    }
    fn terminal(item: &Instance) -> bool {
        matches!(
            item.status.as_str(),
            "failed" | "completed" | "cancelled" | "business-error"
        )
    }
    #[tokio::test]
    async fn retry_records_each_attempt_and_commits_a_typed_route() {
        let (_store_dir, store) = store().await;
        let mock = instance_script(vec![
            response(503, ""),
            response(503, ""),
            response(200, r#""quoted""#),
        ]);
        let engine = engine(retry_graph(), &store, mock.clone());
        for _ in 0..2 {
            let id = engine
                .start("shipping", "1", "parcel", json!({"id":"0800"}))
                .await
                .unwrap();
            let item = wait(&store, &id, terminal).await;
            assert_eq!(item.result, Some(json!("quoted")), "{:?}", item.error);
            let sent = mock.invocations(&id);
            assert_eq!(
                sent.iter().map(|s| s.ordinal).collect::<Vec<_>>(),
                vec![1, 2, 3]
            );
            assert!(sent.iter().all(|s| s.operation == sent[0].operation));
        }
        let id = engine
            .start("shipping", "1", "parcel", json!({"id":"private"}))
            .await
            .unwrap();
        let item = wait(&store, &id, terminal).await;
        assert_eq!(item.status, "failed");
        assert_eq!(item.attempt, 1);
        assert!(item.error.as_ref().unwrap().contains("mock quote"));
        assert!(!item.error.unwrap().contains("private"));
    }

    #[tokio::test]
    async fn boundary_preserves_closed_http_reservation_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = LocalStore::open(&dir.path().join("first")).await.unwrap();
        let mut delayed = response(200, r#""late""#);
        delayed["delay_ms"] = json!(60000);
        let mock = instance_script(vec![delayed]);
        let make =
            |db: &LocalStore| engine(fixture::interrupt_call(can_resume()), db, mock.clone());
        let first = make(&db);
        let id = first
            .start("shipping", "1", "interrupt_call", json!({"id":"0800"}))
            .await
            .unwrap();
        let mut saved = wait(&db, &id, |i| {
            matches!(i.status.as_str(), "failed" | "completed")
        })
        .await;
        assert_eq!(
            saved.result.take(),
            Some(json!("expired")),
            "{:?}",
            saved.error
        );
        let checkpoint = serde_json::to_value(&saved.checkpoint).unwrap();
        assert!(
            checkpoint["boundaries"]["closed"][0]["role"]["Http"]["Active"]["operation"]
                .is_string()
        );
        assert!(checkpoint.get("generated").is_none());
        assert_eq!(mock.invocations(&id).len(), 1);
        saved.status = "running".into();
        let restored = LocalStore::open(&dir.path().join("second")).await.unwrap();
        restored.create(&saved).await.unwrap();
        let second = make(&restored);
        second.recover().await.unwrap();
        let item = wait(&restored, &id, |i| i.status == "completed").await;
        assert_eq!(item.result, Some(json!("expired")));
        assert_eq!(mock.invocations(&id).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn boundary_reply_wins_while_publishing_a_successful_post() {
        let (_dir, db) = store().await;
        let mock = instance_script(vec![response(200, r#""priced""#)]);
        let mut g = graph();
        g.name = "watch_quote";
        g.nodes.push(fixture::boundary_graph().nodes.remove(1));
        g.nodes.push(GraphNode {
            name: "fork",
            kind: GraphNodeKind::Split("and"),
        });
        g.nodes.push(GraphNode {
            name: "join",
            kind: GraphNodeKind::Join {
                split: "fork",
                kind: "and",
            },
        });
        let link = |source, target, label, value| GraphLink {
            source,
            target,
            label,
            value,
            condition: None,
            fallback: false,
        };
        let api = Engine::new(
            Registry::new(Vec::<blkit_core::compiled_graph::Executable>::new()).unwrap(),
            db.clone(),
            1,
        )
        .unwrap();
        let metadata = db.clone();
        // Deliver the accepted answer after evaluating the condition, just
        // before the worker can commit the proposed replacement checkpoint.
        let answer = Arc::new(
            move |_: &Value, _: &std::collections::HashMap<String, Value>| {
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        let request = metadata.requests("race").await.unwrap()[0].id.clone();
                        api.respond("race", &request, json!({"proceed":true}))
                            .await
                            .unwrap();
                    })
                });
                Ok(json!("expired"))
            },
        );
        g.links = vec![
            link("start", "fork", None, None),
            link("fork", "ask", Some("answer"), None),
            link("fork", "quote", Some("price"), None),
            link(
                "ask",
                "join",
                None,
                Some(Arc::new(|_, v| Ok(v["ask"].clone()))),
            ),
            link("ask", "join", None, Some(answer)),
            link(
                "quote",
                "join",
                None,
                Some(Arc::new(|_, v| Ok(v["quote"].clone()))),
            ),
            link(
                "join",
                "done",
                None,
                Some(Arc::new(|_, v| Ok(v["join"].clone()))),
            ),
        ];
        let mut job = Instance::new("race", "shipping", "1", "watch_quote", json!({"id":"0800"}));
        job.checkpoint = Some(g.checkpoint(&job.input).unwrap().snapshot().unwrap());
        db.create(&job).await.unwrap();
        let worker = engine(g, &db, mock.clone());
        worker.recover().await.unwrap();
        let saved = wait(&db, "race", terminal).await;
        assert_eq!(
            saved.result,
            Some(json!({"answer":{"proceed":true},"price":"priced"})),
            "{:?}",
            saved.error
        );
        assert_eq!(mock.invocations("race").len(), 1);
    }

    fn can_resume() -> GraphDefinition<Fixture> {
        let mut graph = graph();
        graph.retry = Some(policy());
        graph
    }

    #[tokio::test]
    async fn reservation_is_bound_to_its_owner_and_survives_a_lost_post() {
        let (_original_dir, original) = store().await;
        let mut delayed = response(200, r#""late""#);
        delayed["delay_ms"] = json!(60000);
        let mock = instance_script(vec![delayed]);
        let first = engine(can_resume(), &original, mock.clone());
        let id = first
            .start("shipping", "1", "parcel", json!({"id":"0800"}))
            .await
            .unwrap();
        let active = wait(&original, &id, |_| !mock.invocations(&id).is_empty()).await;
        let saved = serde_json::to_value(active.checkpoint.as_ref().unwrap()).unwrap();
        let intent = &saved["ready"][0]["role"]["Http"]["Active"];
        assert_eq!(intent["phase"], "Reserved");
        assert_eq!(intent["operation"], mock.invocations(&id)[0].operation);
        first.cancel(&id).await.unwrap();
        assert_eq!(wait(&original, &id, terminal).await.status, "cancelled");
        let (_rejected_dir, rejected) = store().await;
        let mut corrupted = Vec::new();
        for (field, value) in [
            ("ordinal", json!(0)),
            ("ordinal", json!(2)),
            ("activation", json!(2)),
            ("node", json!("other")),
            ("first_ms", json!(2)),
            ("reserved_ms", json!(3)),
            ("operation", json!(uuid::Uuid::new_v4().to_string())),
            ("unresolved", json!(true)),
        ] {
            let mut raw = saved.clone();
            raw["ready"][0]["role"]["Http"]["Active"][field] = value;
            let mut changed = active.clone();
            changed.checkpoint = Some(serde_json::from_value(raw).unwrap());
            corrupted.push(changed);
        }
        let mut wrong_owner = active.clone();
        wrong_owner.id = "sibling".into();
        corrupted.push(wrong_owner);
        let mut changed = active.clone();
        changed.input = json!({"id":"0801"});
        corrupted.push(changed);
        for changed in corrupted {
            let (_db_dir, db) = store().await;
            db.create(&changed).await.unwrap();
            let replacement = engine(can_resume(), &db, mock.clone());
            let error = replacement.recover().await.unwrap_err();
            assert!(error.contains("mismatch"), "{error}");
            let retained = db.get(&changed.id).await.unwrap().unwrap();
            assert_eq!(
                serde_json::to_value(retained.checkpoint).unwrap(),
                serde_json::to_value(changed.checkpoint).unwrap()
            );
            assert_eq!(retained.status, "running");
        }
        rejected.create(&active).await.unwrap();
        assert!(
            engine(retry_graph(), &rejected, mock.clone())
                .recover()
                .await
                .unwrap_err()
                .contains("mismatch")
        );
        let replacement = engine(can_resume(), &rejected, mock.clone());
        replacement.recover().await.unwrap();
        let resolved = wait(&rejected, &id, terminal).await;
        assert_eq!(
            resolved.result,
            Some(json!({"reason":"connection","status":null})),
            "{:?}",
            resolved.error
        );
        assert_eq!(mock.invocations(&id).len(), 1);
        let (_after_dir, after) = store().await;
        let mut committed = resolved;
        committed.status = "running".into();
        committed.result = None;
        after.create(&committed).await.unwrap();
        let final_worker = engine(can_resume(), &after, mock.clone());
        final_worker.recover().await.unwrap();
        assert_eq!(
            wait(&after, &id, terminal).await.result,
            Some(json!({"reason":"connection","status":null}))
        );
        assert_eq!(mock.invocations(&id).len(), 1);
    }

    #[tokio::test]
    async fn definitive_rejection_invalid_success_and_unhandled_failure() {
        for (event, reason, status) in [
            (response(422, "sentinel"), "http_status", json!(422)),
            (response(201, "not JSON"), "invalid_response", json!(201)),
            (
                json!({"delay_ms":0,"result":"timeout"}),
                "timeout",
                Value::Null,
            ),
            (
                json!({"delay_ms":0,"result":"connection_failure"}),
                "connection",
                Value::Null,
            ),
        ] {
            let (_database_dir, database) = store().await;
            let mock = instance_script(vec![event]);
            let engine = engine(can_resume(), &database, mock.clone());
            let id = engine
                .start("shipping", "1", "parcel", json!({"id":"0800"}))
                .await
                .unwrap();
            let result = wait(&database, &id, terminal).await;
            assert_eq!(
                result.result,
                Some(json!({"reason":reason,"status":status})),
                "{:?}",
                result.error
            );
            assert_eq!(mock.invocations(&id).len(), 1);
            assert!(
                !serde_json::to_string(&result.checkpoint)
                    .unwrap()
                    .contains("sentinel")
            );
        }
        let (_database_dir, database) = store().await;
        let mock = instance_script(vec![response(503, "sentinel"), response(422, "sentinel")]);
        let mut g = retry_graph();
        g.links.retain(|link| link.label != Some("uncertain"));
        let worker = engine(g, &database, mock.clone());
        let id = worker
            .start("shipping", "1", "parcel", json!({"id":"0800"}))
            .await
            .unwrap();
        let item = wait(&database, &id, terminal).await;
        assert_eq!(item.status, "failed");
        assert_eq!(item.attempt, 3);
        assert_eq!(
            item.error.as_deref(),
            Some("uncertain reason=http_status status=422")
        );
        assert_eq!(mock.invocations(&id).len(), 2);
    }

    fn parent(parallel: bool) -> GraphDefinition<Fixture> {
        let node = |name, kind| GraphNode::<Fixture> { name, kind };
        let child = |name| {
            node(
                name,
                GraphNodeKind::Subprocess {
                    process: "parcel",
                    input: Arc::new(|input: &Value, _| Ok(input.clone())),
                },
            )
        };
        let link = |source, target, value, label| GraphLink::<Fixture> {
            source,
            target,
            value,
            label,
            condition: None,
            fallback: false,
        };
        let mut nodes = vec![
            node("start", GraphNodeKind::Start),
            child("left"),
            child("right"),
            node("done", GraphNodeKind::End),
            node("failed", GraphNodeKind::Error),
        ];
        let mut links = vec![link("left", "failed", None, Some("error"))];
        if parallel {
            nodes.push(node("split", GraphNodeKind::Split("and")));
            nodes.push(node(
                "join",
                GraphNodeKind::Join {
                    kind: "and",
                    split: "split",
                },
            ));
            links.push(link("start", "split", None, None));
            for name in ["left", "right"] {
                links.push(link("split", name, None, Some(name)));
                links.push(link(
                    name,
                    "join",
                    Some(Arc::new(move |_, values| Ok(values[name].clone()))),
                    None,
                ));
            }
            links.push(link(
                "join",
                "done",
                Some(Arc::new(|_, values| Ok(values["join"].clone()))),
                None,
            ));
        } else {
            links.extend([
                link("start", "left", None, None),
                link("left", "right", None, None),
                link(
                    "right",
                    "done",
                    Some(Arc::new(|_, values| Ok(values["right"].clone()))),
                    None,
                ),
            ]);
        }
        GraphDefinition {
            namespace: "shipping",
            version: "1",
            name: "parent",
            retry: Some(policy()),
            deadline: None,
            decode_input: Box::new(Ok),
            nodes,
            links,
        }
    }

    #[tokio::test]
    async fn shared_mock_sequence_needs_unambiguous_order_and_each_call_has_its_own_identity() {
        for parallel in [true, false] {
            let mock = instance_script(vec![
                response(200, r#""first""#),
                response(200, r#""second""#),
            ]);
            let (_db_dir, db) = store().await;
            let registry = Registry::new(with_mock(
                vec![parent(parallel), can_resume()],
                mock.clone(),
            ))
            .unwrap();
            let worker = Engine::new(registry, db.clone(), 2).unwrap();
            let id = worker
                .start("shipping", "1", "parent", json!({"id":"0800"}))
                .await
                .unwrap();
            let item = wait(&db, &id, terminal).await;
            if parallel {
                assert_eq!(item.status, "failed", "{:?}", item.error);
                assert!(item.error.unwrap().contains("concurrent"));
                assert!(mock.invocations(&id).is_empty());
            } else {
                assert_eq!(item.result, Some(json!("second")), "{:?}", item.error);
                let calls = mock.invocations(&id);
                assert_eq!(calls.len(), 2);
                assert_ne!(calls[0].operation, calls[1].operation);
            }
        }
    }

    #[tokio::test]
    async fn exhausted_child_and_process_retries_preserve_the_same_http_failure() {
        let (_dir, db) = store().await;
        let mock = instance_script(vec![
            response(503, ""),
            response(503, ""),
            response(503, ""),
        ]);
        let mut graph = retry_graph();
        graph.links.retain(|link| link.label != Some("uncertain"));
        let registry = Registry::new(with_mock(vec![parent(false), graph], mock.clone())).unwrap();
        let worker = Engine::new(registry, db.clone(), 1).unwrap();
        let id = worker
            .start("shipping", "1", "parent", json!({"id":"0800"}))
            .await
            .unwrap();
        let item = wait(&db, &id, terminal).await;
        assert_eq!(
            item.error.as_deref(),
            Some("uncertain reason=http_status status=503")
        );
        assert_eq!(item.attempt, 3);
        let raw = serde_json::to_value(item.checkpoint).unwrap();
        let child = raw["children"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap();
        assert_eq!(child["attempt"], 3);
        let calls = mock.invocations(&id);
        assert_eq!(calls.len(), 3);
        assert!(
            calls
                .iter()
                .all(|call| call.operation == calls[0].operation)
        );
    }

    #[tokio::test]
    async fn revisiting_the_same_node_starts_a_new_operation() {
        let (_dir, db) = store().await;
        let mock = instance_script(vec![
            response(200, r#""again""#),
            response(200, r#""done""#),
        ]);
        let mut graph = can_resume();
        graph.nodes.push(GraphNode {
            name: "check",
            kind: GraphNodeKind::Split("xor"),
        });
        graph.links[1].target = "check";
        graph.links[1].value = None;
        graph.links.push(GraphLink::<Fixture> {
            source: "check",
            target: "quote",
            label: Some("repeat"),
            fallback: false,
            condition: Some(Arc::new(|_, fields| Ok(fields["quote"] == "again"))),
            value: None,
        });
        graph.links.push(GraphLink::<Fixture> {
            source: "check",
            target: "done",
            label: Some("end"),
            fallback: true,
            condition: None,
            value: Some(Arc::new(|_, fields| Ok(fields["quote"].clone()))),
        });
        let worker = engine(graph, &db, mock.clone());
        let id = worker
            .start("shipping", "1", "parcel", json!({"id":"0800"}))
            .await
            .unwrap();
        let item = wait(&db, &id, terminal).await;
        assert_eq!(item.result, Some(json!("done")), "{:?}", item.error);
        let calls = mock.invocations(&id);
        assert_eq!(calls.len(), 2);
        assert_ne!(calls[0].operation, calls[1].operation);
        assert_eq!((calls[0].ordinal, calls[1].ordinal), (1, 1));
    }

    #[tokio::test]
    async fn restart_after_child_deadline_resolves_without_dispatch() {
        let (_dir, db) = store().await;
        let mut late = response(200, r#""late""#);
        late["delay_ms"] = json!(4000);
        let mock = instance_script(vec![late]);
        let worker = |db: &LocalStore| {
            let mut child = can_resume();
            child.deadline = Some(blkit_core::DeadlinePolicy {
                duration: Duration::from_millis(500),
                origin: "first_claimed",
            });
            let registry =
                Registry::new(with_mock(vec![parent(false), child], mock.clone())).unwrap();
            Engine::new(registry, db.clone(), 1).unwrap()
        };
        let original = worker(&db);
        let id = original
            .start("shipping", "1", "parent", json!({"id":"0800"}))
            .await
            .unwrap();
        let active = wait(&db, &id, |_| !mock.invocations(&id).is_empty()).await;
        original.cancel(&id).await.unwrap();
        let (_dir2, restored) = store().await;
        restored.create(&active).await.unwrap();
        tokio::time::sleep(Duration::from_millis(520)).await;
        let next = worker(&restored);
        next.recover().await.unwrap();
        let item = wait(&restored, &id, terminal).await;
        assert_eq!(item.terminal_name.as_deref(), Some("failed"));
        assert_eq!(item.attempt, 2);
        assert_eq!(mock.invocations(&id).len(), 1);
    }

    #[tokio::test]
    async fn enclosing_deadlines_discard_pending_responses() {
        for child in [false, true] {
            let mut late = response(200, r#""late""#);
            late["delay_ms"] = json!(4000);
            let mock = instance_script(vec![late]);
            let (_db_dir, db) = store().await;
            let mut child_graph = can_resume();
            let mut root = parent(false);
            let owner = if child { &mut child_graph } else { &mut root };
            owner.deadline = Some(blkit_core::DeadlinePolicy {
                duration: Duration::from_millis(500),
                origin: "first_claimed",
            });
            let registry = Registry::new(with_mock(vec![root, child_graph], mock.clone())).unwrap();
            let worker = Engine::new(registry, db.clone(), 1).unwrap();
            let id = worker
                .start("shipping", "1", "parent", json!({"id":"0800"}))
                .await
                .unwrap();
            let item = wait(&db, &id, terminal).await;
            assert_eq!(item.status, "business-error", "{:?}", item.error);
            assert_eq!(
                item.terminal_name.as_deref(),
                Some(if child { "failed" } else { "timeout" })
            );
            assert_eq!(mock.invocations(&id).len(), 1);
        }
    }
}
