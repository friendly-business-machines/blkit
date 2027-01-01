use crate::fixture;
use blkit::compiled_graph::{
    GraphDefinition, GraphLink, GraphNode, GraphNodeKind, RequestSchema, RequestType,
};
use blkit::{
    compiled_graph::GraphCheckpoint,
    runtime::{Engine, Instance, LocalStore, Registry},
};
use blkit_core as blkit;
use serde_json::json;

fn request_checkpoint() -> GraphCheckpoint {
    let graph = GraphDefinition::<fixture::Fixture> {
        namespace: "test",
        version: "1",
        name: "request",
        retry: None,
        deadline: None,
        decode_input: Box::new(Ok),
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "ask",
                kind: GraphNodeKind::InputRequest {
                    prompt: "Proceed?",
                    schema: RequestSchema {
                        ports: [("proceed".into(), RequestType::Named("Bool".into()))].into(),
                        records: Default::default(),
                        enums: Default::default(),
                    },
                    decode_response: Box::new(Ok),
                },
            },
        ],
        links: vec![GraphLink {
            source: "start",
            target: "ask",
            value: None,
            condition: None,
            fallback: false,
            label: None,
        }],
    };
    graph.checkpoint(&json!(null)).unwrap().snapshot().unwrap()
}

#[tokio::test]
async fn request_is_visible_only_with_committed_checkpoint_and_survives_reopen() {
    let path = std::env::temp_dir().join(format!("blkit-request-atomic-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let checkpoint = request_checkpoint();
    let id = checkpoint.requests()[0].id.clone();
    assert!(
        store
            .commit_checkpoint("missing", &checkpoint)
            .await
            .is_err()
    );
    assert!(store.requests("missing").await.unwrap().is_empty());
    store
        .create(&Instance::new("job", "test", "1", "request", json!(null)))
        .await
        .unwrap();
    assert!(store.requests("job").await.unwrap().is_empty());
    store.commit_checkpoint("job", &checkpoint).await.unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let requests = store.requests("job").await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].id, id);
    assert_eq!(requests[0].prompt, "Proceed?");
    assert_eq!(
        requests[0].schema.ports["proceed"],
        RequestType::Named("Bool".into())
    );
    assert_eq!(
        store
            .get("job")
            .await
            .unwrap()
            .unwrap()
            .checkpoint
            .unwrap()
            .requests()[0]
            .id,
        id
    );
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn answered_request_prevents_unrelated_timed_wait_handoff() {
    let path = std::env::temp_dir().join(format!("blkit-answered-timed-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let checkpoint = request_checkpoint();
    let id = checkpoint.requests()[0].id.clone();
    let mut instance = Instance::new("job", "test", "1", "request", json!(null));
    instance.checkpoint = Some(checkpoint.clone());
    store.create(&instance).await.unwrap();
    let engine = Engine::new(
        Registry::new(Vec::<blkit_core::compiled_graph::Executable>::new()).unwrap(),
        store.clone(),
        1,
    )
    .unwrap();
    engine
        .respond("job", &id, json!({"proceed": true}))
        .await
        .unwrap();
    assert!(!store.set_wait("job", &checkpoint, i64::MAX).await.unwrap());
    let saved = store.get("job").await.unwrap().unwrap();
    assert_eq!(saved.status, "pending");
    assert_eq!(saved.wake_at_ms, None);
    assert_eq!(saved.checkpoint.unwrap().requests()[0].id, id);
    assert!(store.requests("job").await.unwrap().is_empty());
    assert!(
        engine
            .respond("job", &id, json!({"proceed": false}))
            .await
            .is_err()
    );
    drop(engine);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn timed_wait_resume_persists_new_request_with_checkpoint() {
    let path = std::env::temp_dir().join(format!("blkit-resume-request-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    store
        .create(&Instance::new("job", "test", "1", "request", json!(null)))
        .await
        .unwrap();
    store
        .set_wait("job", &GraphCheckpoint::default(), 0)
        .await
        .unwrap();
    let checkpoint = request_checkpoint();
    assert_eq!(
        store.resume_wait("job", &checkpoint).await.unwrap(),
        Some("pending")
    );
    assert_eq!(
        store.requests("job").await.unwrap()[0].id,
        checkpoint.requests()[0].id
    );
    assert_eq!(
        store
            .get("job")
            .await
            .unwrap()
            .unwrap()
            .checkpoint
            .unwrap()
            .requests()
            .len(),
        1
    );
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn terminal_transitions_retire_outstanding_requests_atomically() {
    let path =
        std::env::temp_dir().join(format!("blkit-retire-terminal-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    for id in ["completed", "cancelled", "timeout"] {
        let mut item = Instance::new(id, "test", "1", "request", json!(null));
        item.checkpoint = Some(request_checkpoint());
        if id == "timeout" {
            item.deadline_at_ms = Some(1);
        }
        store.create(&item).await.unwrap();
        assert_eq!(store.requests(id).await.unwrap().len(), 1);
        if id == "timeout" {
            assert_eq!(store.expire_due(1).await.unwrap(), vec![id]);
        } else {
            store.finish(id, id, None, None).await.unwrap();
        }
        assert!(store.requests(id).await.unwrap().is_empty(), "{id}");
    }
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    for id in ["completed", "cancelled", "timeout"] {
        assert!(store.requests(id).await.unwrap().is_empty(), "{id}");
    }
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn retry_waiting_keeps_outstanding_request_for_next_attempt() {
    let path = std::env::temp_dir().join(format!("blkit-retry-request-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut item = Instance::new("job", "test", "1", "request", json!(null));
    item.checkpoint = Some(request_checkpoint());
    let request_id = item.checkpoint.as_ref().unwrap().requests()[0].id.clone();
    store.create(&item).await.unwrap();
    store
        .record_retry("job", 1, 1, Some(1), "temporary task failure")
        .await
        .unwrap();
    assert_eq!(
        store.get("job").await.unwrap().unwrap().status,
        "retry-waiting"
    );
    assert_eq!(store.requests("job").await.unwrap()[0].id, request_id);
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    assert_eq!(store.requests("job").await.unwrap()[0].id, request_id);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn local_cancel_timeout_race_has_one_terminal_winner() {
    let path = std::env::temp_dir().join(format!("blkit-timeout-race-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    for (id, deadline) in [("expired", now - 100), ("cancelled", now + 500)] {
        let mut item = Instance::new(id, "test", "1", "process", json!(null));
        item.deadline_at_ms = Some(deadline);
        store.create(&item).await.unwrap();
    }
    let (timeout, cancel) = tokio::join!(
        store.expire_due(now),
        store.finish("expired", "cancelled", None, None)
    );
    assert_eq!(timeout.unwrap(), vec!["expired"]);
    assert!(cancel.is_err());
    assert_eq!(
        store
            .get("expired")
            .await
            .unwrap()
            .unwrap()
            .terminal_name
            .as_deref(),
        Some("timeout")
    );
    store
        .finish("cancelled", "cancelled", None, None)
        .await
        .unwrap();
    assert!(store.expire_due(i64::MAX).await.unwrap().is_empty());
    assert_eq!(
        store.get("cancelled").await.unwrap().unwrap().status,
        "cancelled"
    );
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn expired_deadline_wins_over_late_completion_and_cancellation() {
    let path = std::env::temp_dir().join(format!("blkit-timeout-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    for (id, status) in [
        ("queued", "pending"),
        ("waiting", "waiting"),
        ("running", "running"),
        ("retry", "retry-waiting"),
    ] {
        let mut item = Instance::new(id, "test", "1", "process", json!(null));
        item.status = status.into();
        item.deadline_origin = Some("queued".into());
        item.deadline_duration_ms = Some(5);
        item.deadline_at_ms = Some(100);
        store.create(&item).await.unwrap();
    }
    assert!(store.expire_due(99).await.unwrap().is_empty());
    assert_eq!(store.expire_due(100).await.unwrap().len(), 4);
    assert!(store.expire_due(101).await.unwrap().is_empty());
    for id in ["queued", "waiting", "running", "retry"] {
        assert_eq!(
            store.get(id).await.unwrap().unwrap().status,
            "business-error"
        );
        assert_eq!(
            store
                .get(id)
                .await
                .unwrap()
                .unwrap()
                .terminal_name
                .as_deref(),
            Some("timeout")
        );
        assert!(
            store
                .finish(id, "completed", Some(json!(1)), None)
                .await
                .is_err()
        );
        assert!(store.finish(id, "cancelled", None, None).await.is_err());
        assert_eq!(
            store.get(id).await.unwrap().unwrap().status,
            "business-error"
        );
    }
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn wake_and_deadline_metadata_survive_reopen_and_due_selection() {
    let path = std::env::temp_dir().join(format!("blkit-wake-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut item = Instance::new("due", "orders", "1", "route", json!(1));
    item.status = "waiting".into();
    item.wake_at_ms = Some(100);
    item.first_claim_at_ms = Some(25);
    item.deadline_origin = Some("queued".into());
    item.deadline_duration_ms = Some(300_000);
    item.deadline_at_ms = Some(item.queued_at_ms + 300_000);
    store.create(&item).await.unwrap();
    assert!(store.due_waits(99).await.unwrap().is_empty());
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let loaded = store.get("due").await.unwrap().unwrap();
    assert_eq!(loaded.wake_at_ms, Some(100));
    assert_eq!(loaded.first_claim_at_ms, Some(25));
    assert_eq!(loaded.deadline_origin.as_deref(), Some("queued"));
    assert_eq!(loaded.deadline_at_ms, item.deadline_at_ms);
    assert_eq!(store.due_waits(100).await.unwrap()[0].id, "due");
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn local_first_claim_deadline_is_not_reset_by_retry() {
    let path = std::env::temp_dir().join(format!("blkit-first-claim-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut item = Instance::new("job", "orders", "1", "route", json!(1));
    item.deadline_origin = Some("first_claimed".into());
    item.deadline_duration_ms = Some(300_000);
    store.create(&item).await.unwrap();
    store.begin_attempt("job").await.unwrap();
    let first = store.get("job").await.unwrap().unwrap();
    let start = first.first_claim_at_ms.unwrap();
    assert_eq!(first.deadline_at_ms, Some(start + 300_000));
    store
        .record_retry("job", 1, 100, Some(1), "retry")
        .await
        .unwrap();
    store.begin_attempt("job").await.unwrap();
    let second = store.get("job").await.unwrap().unwrap();
    assert_eq!(second.first_claim_at_ms, Some(start));
    assert_eq!(second.deadline_at_ms, Some(start + 300_000));
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn legacy_checkpoint_recovery_fails_without_changing_stored_work() {
    let path =
        std::env::temp_dir().join(format!("blkit-legacy-checkpoint-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut item = Instance::new("legacy", "test", "1", "work", json!(null));
    item.checkpoint = Some(
        serde_json::from_value(json!({
            "ready": [{"node":"remaining","incoming":"finished","id":2,"role":"Task","values":{"finished":4},"path":[]}], "completed":{"finished":4},
            "selected":{}, "progress":{}, "outcome":null, "terminal":null
        }))
        .unwrap(),
    );
    store.create(&item).await.unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let before = store.get("legacy").await.unwrap().unwrap();
    let engine = Engine::new(
        Registry::new(Vec::<blkit_core::compiled_graph::Executable>::new()).unwrap(),
        store.clone(),
        1,
    )
    .unwrap();
    assert!(
        engine
            .recover()
            .await
            .unwrap_err()
            .contains("unsupported checkpoint version")
    );
    let after = store.get("legacy").await.unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&after).unwrap(),
        serde_json::to_value(&before).unwrap()
    );
    assert_eq!(after.checkpoint.unwrap().completed["finished"], json!(4));
    drop(engine);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn nested_legacy_checkpoint_recovery_preserves_parent_and_child() {
    let path = std::env::temp_dir().join(format!("blkit-nested-legacy-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut parent = serde_json::to_value(GraphCheckpoint::default()).unwrap();
    let mut child = parent.clone();
    child.as_object_mut().unwrap().remove("version");
    assert_eq!(parent["version"], json!(4));
    parent["children"] = json!({"1": {"process": "child", "input": null, "checkpoint": child}});
    let mut item = Instance::new("nested", "test", "1", "work", json!(null));
    item.checkpoint = Some(serde_json::from_value(parent).unwrap());
    store.create(&item).await.unwrap();
    let before = serde_json::to_value(store.get("nested").await.unwrap()).unwrap();
    let engine = Engine::new(
        Registry::new(Vec::<blkit_core::compiled_graph::Executable>::new()).unwrap(),
        store.clone(),
        1,
    )
    .unwrap();
    assert!(
        engine
            .recover()
            .await
            .unwrap_err()
            .contains("unsupported checkpoint version")
    );
    assert_eq!(
        serde_json::to_value(store.get("nested").await.unwrap()).unwrap(),
        before
    );
    drop(engine);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn default_checkpoint_is_current_but_old_json_is_not() {
    GraphCheckpoint::default().ensure_supported().unwrap();
    let mut json = serde_json::to_value(GraphCheckpoint::default()).unwrap();
    json.as_object_mut().unwrap().remove("version");
    let old: GraphCheckpoint = serde_json::from_value(json).unwrap();
    assert!(
        old.ensure_supported()
            .unwrap_err()
            .contains("unsupported checkpoint version")
    );
}

#[tokio::test]
async fn checkpoint_retry_metadata_and_named_terminal_survive_reopen() {
    let path = std::env::temp_dir().join(format!("blkit-checkpoint-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut checkpoint = GraphCheckpoint::default();
    checkpoint.completed.insert("b".into(), json!(12));
    checkpoint.selected.insert("fork".into(), vec![1, 2]);
    let mut instance = Instance::new("checkpoint", "orders", "1.0", "decide", json!(7));
    instance.checkpoint = Some(checkpoint.clone());
    store.create(&instance).await.unwrap();
    checkpoint.completed.insert("c".into(), json!(15));
    store
        .commit_checkpoint("checkpoint", &checkpoint)
        .await
        .unwrap();
    store
        .record_retry("checkpoint", 1, 1_000, Some(1_010), "task failed")
        .await
        .unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let retry = store.get("checkpoint").await.unwrap().unwrap();
    assert_eq!(retry.status, "retry-waiting");
    assert_eq!(retry.attempt, 1);
    assert_eq!(retry.first_failure_at, Some(1_000));
    assert_eq!(retry.next_eligible_at, Some(1_010));
    assert_eq!(retry.error.as_deref(), Some("task failed"));
    assert_eq!(retry.checkpoint.as_ref().unwrap().completed["b"], json!(12));
    assert_eq!(retry.checkpoint.as_ref().unwrap().completed["c"], json!(15));
    assert_eq!(
        retry.checkpoint.as_ref().unwrap().selected["fork"],
        vec![1, 2]
    );
    store
        .finish_named("checkpoint", "business-error", "rejected", None, None)
        .await
        .unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let terminal = store.get("checkpoint").await.unwrap().unwrap();
    assert_eq!(terminal.terminal_name.as_deref(), Some("rejected"));
    assert_eq!(terminal.status, "business-error");
    assert_eq!(terminal.attempt, 1);
    assert_eq!(terminal.checkpoint.unwrap().completed["b"], json!(12));
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn upgrading_an_old_store_keeps_terminal_records_and_adds_checkpoint_columns() {
    let path = std::env::temp_dir().join(format!("blkit-migration-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let db = turso::Builder::new_local(path.to_str().unwrap())
        .build()
        .await
        .unwrap();
    let conn = db.connect().unwrap();
    conn.execute("CREATE TABLE instances (id TEXT PRIMARY KEY, namespace TEXT NOT NULL, version TEXT NOT NULL, process TEXT NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL, result TEXT, error TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL)", ()).await.unwrap();
    conn.execute("INSERT INTO instances VALUES ('old', 'orders', '1.0', 'decide', '7', 'completed', '\"ok\"', NULL, 10, 11)", ()).await.unwrap();
    drop(conn);
    drop(db);
    let store = LocalStore::open(&path).await.unwrap();
    let old = store.get("old").await.unwrap().unwrap();
    assert_eq!(old.status, "completed");
    assert_eq!(old.result, Some(json!("ok")));
    assert_eq!(old.attempt, 0);
    assert!(old.checkpoint.is_none());
    assert!(old.terminal_name.is_none());
    assert_eq!(old.queued_at_ms, 10_000);
    assert!(old.first_claim_at_ms.is_none());
    store
        .create(&Instance::new("new", "orders", "1.0", "decide", json!(8)))
        .await
        .unwrap();
    store
        .commit_checkpoint("new", &GraphCheckpoint::default())
        .await
        .unwrap();
    drop(store);
    let reopened = LocalStore::open(&path).await.unwrap();
    assert!(
        reopened
            .get("new")
            .await
            .unwrap()
            .unwrap()
            .checkpoint
            .is_some()
    );
    assert_eq!(
        reopened.get("old").await.unwrap().unwrap().result,
        Some(json!("ok"))
    );
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn persisted_instance_and_terminal_result_survive_reopen() {
    let path = std::env::temp_dir().join(format!("blkit-store-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    store
        .create(&Instance::new(
            "case-1",
            "orders",
            "1.0",
            "decide",
            json!({"total":"12.50"}),
        ))
        .await
        .unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    assert_eq!(
        store.get("case-1").await.unwrap().unwrap().status,
        "pending"
    );
    store
        .finish("case-1", "completed", Some(json!("approved")), None)
        .await
        .unwrap();
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    let instance = store.get("case-1").await.unwrap().unwrap();
    assert_eq!(instance.namespace, "orders");
    assert_eq!(instance.version, "1.0");
    assert_eq!(instance.input, json!({"total":"12.50"}));
    assert_eq!(instance.status, "completed");
    assert_eq!(instance.result, Some(json!("approved")));
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn startup_fails_incomplete_instances_without_replaying_terminal_records() {
    let path = std::env::temp_dir().join(format!("blkit-recovery-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    for (id, state) in [
        ("pending", "pending"),
        ("running", "running"),
        ("cancelling", "cancelling"),
        ("completed", "completed"),
    ] {
        store
            .create(&Instance::new(id, "orders", "1.0", "decide", json!(3)))
            .await
            .unwrap();
        if state != "pending" {
            store.finish(id, state, None, None).await.unwrap();
        }
    }
    drop(store);
    let store = LocalStore::open(&path).await.unwrap();
    store.recover_interrupted().await.unwrap();
    for id in ["pending", "running", "cancelling"] {
        let item = store.get(id).await.unwrap().unwrap();
        assert_eq!(item.status, "failed", "{id}");
        assert!(item.error.unwrap().contains("interrupted"));
    }
    assert_eq!(
        store.get("completed").await.unwrap().unwrap().status,
        "completed"
    );
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn acknowledged_write_survives_abrupt_process_exit() {
    const KEY: &str = "BLKIT_STORE_CRASH_CHILD";
    if let Ok(path) = std::env::var(KEY) {
        let store = LocalStore::open(std::path::Path::new(&path)).await.unwrap();
        store
            .create(&Instance::new(
                "crash-case",
                "orders",
                "1.0",
                "decide",
                json!(7),
            ))
            .await
            .unwrap();
        store
            .finish("crash-case", "completed", Some(json!("ok")), None)
            .await
            .unwrap();
        std::process::exit(0);
    }
    let path = std::env::temp_dir().join(format!("blkit-crash-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::acknowledged_write_survives_abrupt_process_exit",
        ])
        .env(KEY, &path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let store = LocalStore::open(&path).await.unwrap();
    assert_eq!(
        store.get("crash-case").await.unwrap().unwrap().result,
        Some(json!("ok"))
    );
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn concurrent_acknowledged_transitions_survive_reopen() {
    let path = std::env::temp_dir().join(format!("blkit-concurrent-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = LocalStore::open(&path).await.unwrap();
    let mut jobs = Vec::new();
    for index in 0..24 {
        let store = store.clone();
        jobs.push(tokio::spawn(async move {
            let id = format!("job-{index}");
            store
                .create(&Instance::new(&id, "orders", "1.0", "decide", json!(index)))
                .await
                .unwrap();
            store
                .finish(&id, "completed", Some(json!(index)), None)
                .await
                .unwrap();
        }));
    }
    for job in jobs {
        job.await.unwrap();
    }
    drop(store);
    let reopened = LocalStore::open(&path).await.unwrap();
    for index in 0..24 {
        let item = reopened
            .get(&format!("job-{index}"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(item.status, "completed");
        assert_eq!(item.result, Some(json!(index)));
    }
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn boundary_commit_serializes_with_an_accepted_reply() {
    let path = std::env::temp_dir().join(format!("blkit-boundary-{}.db", std::process::id()));
    let store = LocalStore::open(&path).await.unwrap();
    let graph = fixture::boundary_graph();
    let mut live = graph.checkpoint_at(&json!(null), 1000).unwrap();
    let initial = live.snapshot().unwrap();
    let id = initial.requests()[0].id.clone();
    graph.resume_due(&json!(null), &mut live, 1150).unwrap();
    assert_eq!(live.outcome(), Some(&json!("first")));
    let interrupt = live.snapshot().unwrap();
    graph.restore(&interrupt).unwrap();
    for invalid in [0, u64::MAX] {
        let mut bad = serde_json::to_value(&interrupt).unwrap();
        bad["boundaries"]["closed"][0]["id"] = json!(invalid);
        assert!(
            graph
                .restore(&serde_json::from_value(bad).unwrap())
                .is_err()
        );
    }
    let engine = Engine::new(
        Registry::new(Vec::<blkit::compiled_graph::Executable>::new()).unwrap(),
        store.clone(),
        1,
    )
    .unwrap();
    for job in ["before", "after"] {
        let mut instance = Instance::new(job, "test", "1", "boundary_test", json!(null));
        instance.checkpoint = Some(initial.clone());
        store.create(&instance).await.unwrap();
        if job == "before" {
            engine
                .respond(job, &id, json!({"proceed":true}))
                .await
                .unwrap();
            assert!(store.commit_checkpoint(job, &interrupt).await.is_err());
            assert_eq!(
                store
                    .get(job)
                    .await
                    .unwrap()
                    .unwrap()
                    .checkpoint
                    .unwrap()
                    .requests()[0]
                    .id,
                id
            );
        } else {
            store.commit_checkpoint(job, &interrupt).await.unwrap();
            assert!(
                engine
                    .respond(job, &id, json!({"proceed":true}))
                    .await
                    .is_err()
            );
            assert!(store.requests(job).await.unwrap().is_empty());
        }
    }
    drop(engine);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn boundary_request_wakes_after_restart_without_retry() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("boundary");
    let graph = fixture::boundary_graph();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    for (id, entry) in [("reply", now + 60000), ("timer", now - 1000)] {
        let state = graph.checkpoint_at(&json!(null), entry).unwrap();
        let mut job = Instance::new(id, "test", "1", "boundary_test", json!(null));
        job.status = "waiting".into();
        job.wake_at_ms = graph.waiting_until(&state);
        job.checkpoint = Some(state.snapshot().unwrap());
        LocalStore::open(&db)
            .await
            .unwrap()
            .create(&job)
            .await
            .unwrap();
    }
    let store = LocalStore::open(&db).await.unwrap();
    let request = store.requests("reply").await.unwrap()[0].id.clone();
    let engine = Engine::new(Registry::new(vec![graph]).unwrap(), store.clone(), 1).unwrap();
    engine.recover().await.unwrap();
    engine
        .respond("reply", &request, json!({"proceed":true}))
        .await
        .unwrap();
    for (id, expected) in [
        ("reply", json!({"proceed":true})),
        ("timer", json!("first")),
    ] {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let saved = store.get(id).await.unwrap().unwrap();
                if saved.status == "completed" {
                    assert_eq!(saved.result, Some(expected));
                    assert!(saved.attempt <= 1);
                    assert!(store.requests(id).await.unwrap().is_empty());
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[test]
fn boundary_pause_and_equal_due_timer_use_flow_order() {
    let mut graph = fixture::boundary_graph();
    graph.nodes[1].kind =
        blkit::compiled_graph::GraphNodeKind::PauseFor(std::time::Duration::from_millis(150));
    let state = graph.checkpoint_at(&json!(null), 1000).unwrap();
    let mut live = graph.restore(&state.snapshot().unwrap()).unwrap();
    graph.resume_due(&json!(null), &mut live, 1150).unwrap();
    assert_eq!(live.outcome(), Some(&json!("first")));
    assert!(graph.waiting_until(&live).is_none());
}

#[test]
fn boundary_rejects_non_interrupting_error_metadata() {
    let mut graph = fixture::boundary_graph();
    graph.name = "invalid_error";
    assert!(matches!(graph.checkpoint(&json!(null)),Err(error) if error.contains("interrupting")));
}

#[test]
fn boundary_controlled_clock_rejects_invalid_instants_before_mutation() {
    let mut graph = fixture::boundary_graph();
    graph.nodes[1].kind = GraphNodeKind::Task(std::sync::Arc::new(|_, _| Ok(json!(true))));
    let input = json!(null);
    for at in [0, -1] {
        assert!(graph.checkpoint_at(&input, at).is_err());
        let mut live = graph.checkpoint_at(&input, 1).unwrap();
        let before = serde_json::to_value(live.snapshot().unwrap()).unwrap();
        let task = graph.runnable(&live)[0].0;
        assert!(graph.step_at(&input, &mut live, task, at).is_err());
        assert!(graph.resume_due(&input, &mut live, at).is_err());
        assert_eq!(
            before,
            serde_json::to_value(live.snapshot().unwrap()).unwrap()
        );
    }
}

#[test]
fn boundary_pending_json_null_survives_restart() {
    use std::sync::Arc;
    let mut graph = fixture::boundary_graph();
    graph.name = "pending_null";
    let mut side = fixture::boundary_graph().nodes.remove(1);
    side.name = "receipt";
    graph.nodes.push(side);
    graph.links[1].value = Some(Arc::new(|_, _| Ok(json!(null))));
    graph.links[2].target = "receipt";
    graph.links[2].value = None;
    graph.links[3].source = "receipt";
    graph.links[3].value = None;
    let input = json!(null);
    let mut state = graph.checkpoint_at(&input, 1).unwrap();
    let id = state.requests()[0].id.clone();
    graph.resume_due(&input, &mut state, 101).unwrap();
    graph
        .complete_request(&input, &mut state, &id, json!({"proceed":true}))
        .unwrap();
    assert!(state.outcome().is_none());
    let mut state = graph.restore(&state.snapshot().unwrap()).unwrap();
    let receipt = state.requests()[0].id.clone();
    graph
        .complete_request(&input, &mut state, &receipt, json!({"proceed":true}))
        .unwrap();
    assert_eq!(state.outcome(), Some(&json!(null)));
}
