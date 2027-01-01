use super::*;

pub(super) fn compiled_child<'a, D: GraphData>(
    graph: &GraphDefinition<D>,
    name: &str,
    definitions: &'a Definitions<D>,
) -> Result<&'a Arc<GraphDefinition<D>>, String> {
    definitions
        .get(&(graph.namespace.into(), graph.version.into(), name.into()))
        .ok_or_else(|| format!("missing compiled subprocess: {name}"))
}

pub(super) fn resolve_children<D: GraphData>(
    graph: &GraphDefinition<D>,
    input: &D::Value,
    state: &mut LiveState<D>,
    definitions: &Definitions<D>,
    path: &[u64],
    ended: &mut Vec<Vec<u64>>,
) -> Result<bool, String> {
    let mut changed = false;
    for (id, name) in graph
        .ready_activations(state)
        .into_iter()
        .map(|(id, name)| (id, name.to_owned()))
        .collect::<Vec<_>>()
    {
        if state.terminal().is_some() || state.outcome().is_some() {
            break;
        }
        let Some(GraphNodeKind::Subprocess {
            process,
            input: evaluate,
        }) = graph
            .nodes
            .iter()
            .find(|node| node.name == name)
            .map(|node| &node.kind)
        else {
            continue;
        };
        let child = compiled_child(graph, process, definitions)?;
        if !state.children.contains_key(&id) {
            let source = graph.activation_input(state, id, input)?;
            let values = graph.activation_values(state, id)?;
            let child_input: D::Value = evaluate(source, values)?.into();
            let now = crate::store::now_ms();
            let entered = graph.activation_started_at(state, id)?;
            let entered = if entered == 0 { now } else { entered };
            let deadline_at_ms = child.child_deadline(entered, now)?;
            graph.initialize_child(
                state,
                id,
                ChildActivation {
                    process: (*process).into(),
                    checkpoint: Box::new(child.begin(&child_input)?),
                    input: child_input,
                    entered_at_ms: entered,
                    first_claimed_at_ms: Some(now),
                    attempt: 1,
                    first_failure_at_ms: None,
                    next_eligible_at_ms: None,
                    deadline_at_ms,
                },
            )?;
            changed = true;
        }
        let nested = state
            .inner
            .children
            .get_mut(&id)
            .ok_or("missing child activation")?;
        let now = crate::store::now_ms();
        nested.checkpoint.ensure_supported()?;
        let mut child_path = path.to_vec();
        child_path.push(id);
        if nested.checkpoint.has_boundaries()
            && (nested.checkpoint.outcome().is_some() || nested.checkpoint.terminal().is_some())
        {
            if nested.checkpoint.terminal().is_some() {
                ended.push(child_path);
            }
            graph.finish_child(input, state, id)?;
            changed = true;
            continue;
        }
        if nested.deadline_at_ms.is_some_and(|at| at <= now) {
            nested
                .checkpoint
                .inner
                .finish(Err(GraphTerminal::Error("timeout".into())));
        } else {
            child.check_loop_bounds(&mut nested.checkpoint, now)?;
        }
        if nested.next_eligible_at_ms.is_some_and(|at| at <= now) {
            nested.next_eligible_at_ms = None;
            nested.attempt = nested.attempt.saturating_add(1);
            changed = true;
        }
        if child
            .waiting_until(&nested.checkpoint)
            .is_some_and(|wake| wake <= now)
        {
            child.resume_due(&nested.input, &mut nested.checkpoint, now)?;
            changed = true;
        }
        changed |= resolve_children(
            child,
            &nested.input,
            &mut nested.checkpoint,
            definitions,
            &child_path,
            ended,
        )?;
        if nested.checkpoint.outcome().is_some() || nested.checkpoint.terminal().is_some() {
            changed = true;
            // Commit the child's closed request IDs before returning its
            // result. Removing the scope here would bypass the reply fence.
            if !nested.checkpoint.has_boundaries() {
                if nested.checkpoint.terminal().is_some() {
                    ended.push(child_path);
                }
                graph.finish_child(input, state, id)?;
            }
        }
    }
    Ok(changed)
}

pub(super) async fn signal_child_scopes(
    context: &Context,
    ended: &[Vec<u64>],
    scopes: &mut HashMap<usize, (Vec<u64>, u64)>,
    in_flight: &mut HashSet<(Vec<u64>, u64)>,
) {
    if ended.is_empty() {
        return;
    }
    let mut state = context.state.lock().await;
    let keys: Vec<_> = scopes
        .iter()
        .filter(|(_, (path, _))| ended.iter().any(|scope| path.starts_with(scope)))
        .map(|(key, _)| *key)
        .collect();
    let mut hooks = Vec::new();
    for key in keys {
        if let Some((path, id)) = scopes.remove(&key) {
            in_flight.remove(&(path, id));
        }
        if let Some(hook) = state.in_flight.remove(&key) {
            hooks.push(hook);
        }
    }
    drop(state);
    for hook in hooks {
        hook();
    }
}

pub(super) fn nested_wake<D: GraphData>(
    graph: &GraphDefinition<D>,
    state: &LiveState<D>,
    definitions: &Definitions<D>,
) -> Result<Option<i64>, String> {
    wake_after(graph, state, definitions, i64::MIN)
}

// An already-eligible call waits for a permit or for an in-flight task.
// Scheduling its elapsed timer again would continuously cancel that wait.
pub(super) fn future_wake<D: GraphData>(
    graph: &GraphDefinition<D>,
    state: &LiveState<D>,
    definitions: &Definitions<D>,
) -> Result<Option<i64>, String> {
    wake_after(graph, state, definitions, crate::store::now_ms())
}

fn wake_after<D: GraphData>(
    graph: &GraphDefinition<D>,
    state: &LiveState<D>,
    definitions: &Definitions<D>,
    http_after: i64,
) -> Result<Option<i64>, String> {
    let mut next = graph.waiting_until(state);
    for (_, at) in state.http_waits().filter(|(_, at)| *at > http_after) {
        next = Some(next.map_or(at, |prior| prior.min(at)));
    }
    for child in state.children.values() {
        for at in [child.deadline_at_ms, child.next_eligible_at_ms]
            .into_iter()
            .flatten()
        {
            next = Some(next.map_or(at, |prior| prior.min(at)));
        }
        let definition = compiled_child(graph, &child.process, definitions)?;
        // The child retry is already included above. Its HTTP calls cannot
        // run earlier, but descendant deadlines still need to wake us.
        let after = child
            .next_eligible_at_ms
            .map_or(http_after, |at| at.max(http_after));
        if let Some(at) = wake_after(definition, &child.checkpoint, definitions, after)? {
            next = Some(next.map_or(at, |prior| prior.min(at)));
        }
    }
    Ok(next)
}

pub(super) fn nested_pending<D: GraphData>(
    graph: &GraphDefinition<D>,
    state: &LiveState<D>,
    definitions: &Definitions<D>,
) -> Result<bool, String> {
    if graph.has_pending(state) {
        return Ok(true);
    }
    for child in state.children.values() {
        let definition = compiled_child(graph, &child.process, definitions)?;
        if nested_pending(definition, &child.checkpoint, definitions)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn resume_nested_pending<D: GraphData>(
    graph: &GraphDefinition<D>,
    input: &D::Value,
    state: &mut LiveState<D>,
    definitions: &Definitions<D>,
) -> Result<(), String> {
    if graph.has_pending(state) {
        graph.resume_pending(input, state)?;
    }
    for child in state.inner.children.values_mut() {
        let definition = compiled_child(graph, &child.process, definitions)?;
        resume_nested_pending(definition, &child.input, &mut child.checkpoint, definitions)?;
    }
    Ok(())
}

pub(super) fn nested_state<'a, D: GraphData>(
    state: &'a mut LiveState<D>,
    path: &[u64],
) -> Result<&'a mut LiveState<D>, String> {
    if let Some((first, rest)) = path.split_first() {
        nested_state::<D>(
            &mut state
                .inner
                .children
                .get_mut(first)
                .ok_or("missing child activation")?
                .checkpoint,
            rest,
        )
    } else {
        Ok(state)
    }
}

#[cfg(all(test, feature = "mock-http"))]
#[test]
fn http_backoff_respects_child_suspension_and_capacity() {
    use crate::{
        compiled_graph::{GraphLink, GraphNode, Producer},
        fixture::Fixture,
        outbound::{Http, Request, Service, Transport, mock::Mock},
    };
    struct City(Value);
    impl From<City> for Value {
        fn from(city: City) -> Self {
            city.0
        }
    }
    impl Producer<Fixture> for City {
        const NODE: &'static str = "lookup";
    }
    const SERVICE: Service = Service {
        name: "directory",
        bearer: false,
    };
    let call = Http::<Fixture>::bind::<City>(
        SERVICE,
        |_, _, _| {
            Ok(Request {
                service: SERVICE,
                path: "/city",
                query: String::new(),
                body: None,
                provider: false,
                timeout: Duration::from_secs(5),
                retry: Some(crate::RetryPolicy {
                    max_retries: 2,
                    retry_for: Duration::from_secs(10),
                    retry_delay: Duration::from_secs(1),
                    backoff: "exponential",
                }),
                namespace: "delivery",
                version: "1",
                peer: "lookup",
                inputs: Value::Null,
            })
        },
        |_| Ok(City(Value::Null)),
        |_, _| City(Value::Null),
    );
    let graph = GraphDefinition::<Fixture> {
        namespace: "delivery",
        version: "1",
        name: "places",
        deadline: None,
        retry: None,
        decode_input: Box::new(Ok),
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "lookup",
                kind: GraphNodeKind::Http(call),
            },
        ],
        links: vec![GraphLink {
            source: "start",
            target: "lookup",
            label: None,
            fallback: false,
            condition: None,
            value: None,
        }],
    };
    let mut child = graph.checkpoint(&Value::Null).unwrap();
    let id = graph.ready_activations(&child)[0].0;
    let transport = Transport::Mock(Arc::new(Mock::new("[]").unwrap()));
    let reserve = |state: &mut _| {
        graph
            .reserve_http(&Value::Null, state, id, "abc", &transport)
            .unwrap()
    };
    drop(reserve(&mut child).unwrap());
    // Recovery of an interrupted GET schedules its next eligible instant.
    assert!(reserve(&mut child).is_none());
    let definitions = Definitions::new();
    let at = nested_wake(&graph, &child, &definitions).unwrap().unwrap();
    assert_eq!(
        wake_after(&graph, &child, &definitions, at - 1).unwrap(),
        Some(at)
    );
    assert_eq!(wake_after(&graph, &child, &definitions, at).unwrap(), None);
    let mut parent = graph.checkpoint(&Value::Null).unwrap();
    parent.inner.children.insert(
        1,
        ChildActivation {
            process: "places".into(),
            input: Value::Null,
            checkpoint: Box::new(child),
            entered_at_ms: at - 1000,
            first_claimed_at_ms: Some(at - 1000),
            attempt: 1,
            first_failure_at_ms: Some(at - 1000),
            next_eligible_at_ms: Some(at + 1000),
            deadline_at_ms: None,
        },
    );
    let graph = Arc::new(graph);
    let definitions = Definitions::from([(
        ("delivery".into(), "1".into(), "places".into()),
        graph.clone(),
    )]);
    assert_eq!(
        nested_wake(&graph, &parent, &definitions).unwrap(),
        Some(at + 1000)
    );
    parent.inner.children.get_mut(&1).unwrap().deadline_at_ms = Some(at + 100);
    assert_eq!(
        nested_wake(&graph, &parent, &definitions).unwrap(),
        Some(at + 100)
    );
}

#[cfg(all(test, feature = "local-persistence"))]
#[tokio::test]
async fn boundary_child_timer_cannot_hide_an_accepted_reply_on_return() {
    use crate::fixture::boundary_graph;
    use serde_json::json;
    let mut parent = boundary_graph();
    parent.name = "parent";
    parent.links.truncate(2);
    parent.nodes[1].kind = GraphNodeKind::Subprocess {
        process: "boundary_test",
        input: Arc::new(|_, _| Ok(Value::Null)),
    };
    let child = boundary_graph();
    let mut state = parent.checkpoint(&Value::Null).unwrap();
    let id = parent.ready_activations(&state)[0].0;
    let entered = parent.activation_started_at(&state, id).unwrap();
    parent
        .initialize_child(
            &mut state,
            id,
            ChildActivation {
                process: "boundary_test".into(),
                input: Value::Null,
                checkpoint: Box::new(child.checkpoint_at(&Value::Null, 1000).unwrap()),
                entered_at_ms: entered,
                first_claimed_at_ms: Some(entered),
                attempt: 1,
                first_failure_at_ms: None,
                next_eligible_at_ms: None,
                deadline_at_ms: None,
            },
        )
        .unwrap();
    let definitions = Definitions::from([(
        ("test".into(), "1".into(), "boundary_test".into()),
        Arc::new(child),
    )]);
    let dir = tempfile::tempdir().unwrap();
    let store = LocalStore::open(&dir.path().join("reply")).await.unwrap();
    let mut job = Instance::new("both", "test", "1", "parent", Value::Null);
    job.checkpoint = Some(state.snapshot().unwrap());
    store.create(&job).await.unwrap();
    let request = state.requests()[0].id.clone();
    let mut next = state.fork();
    assert!(
        resolve_children(
            &parent,
            &Value::Null,
            &mut next,
            &definitions,
            &[],
            &mut vec![]
        )
        .unwrap()
    );
    store
        .accept_response_with_attachments("both", &request, &json!({"proceed":true}), &[])
        .await
        .unwrap();
    let proposed = next.snapshot().unwrap();
    assert_eq!(
        store
            .commit_checkpoint("both", &proposed)
            .await
            .unwrap_err(),
        crate::store::REPLY_WON
    );
    assert_eq!(store.answers("both").await.unwrap()[0].0, request);
}
