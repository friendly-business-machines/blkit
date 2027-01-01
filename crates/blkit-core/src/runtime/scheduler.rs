use super::*;

#[cfg(feature = "local-persistence")]
pub(super) async fn run_named(
    graph: Arc<Executable>,
    instance: Instance,
    permits: Arc<Semaphore>,
    context: Context,
) {
    let Some(mut checkpoint) = instance.checkpoint else {
        return;
    };
    let mut next_eligible_at = instance.next_eligible_at;
    let mut wake_at_ms = instance.wake_at_ms;
    'run: loop {
        if let Some(wake) = wake_at_ms.take() {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(wake.saturating_sub(crate::store::now_ms()).max(0) as u64)) => {},
                    _ = context.response_notified() => {},
                }
                let mut status = context.state.lock().await;
                let Ok(Some(saved)) = context.store.as_ref().unwrap().get(&instance.id).await
                else {
                    break 'run;
                };
                if saved.status == "waiting"
                    && saved
                        .wake_at_ms
                        .is_some_and(|at| at > crate::store::now_ms())
                {
                    continue;
                }
                let Some(mut next) = saved.checkpoint else {
                    break 'run;
                };
                let resumed = if saved.status == "waiting" {
                    if graph.scope.resume(&instance.input, &mut next).is_err() {
                        break 'run;
                    }
                    let Ok(Some(resumed)) = context
                        .store
                        .as_ref()
                        .unwrap()
                        .resume_wait(&instance.id, &next)
                        .await
                    else {
                        break 'run;
                    };
                    resumed
                } else if matches!(saved.status.as_str(), "pending" | "running") {
                    if saved.status == "pending" {
                        "pending"
                    } else {
                        "running"
                    }
                } else {
                    break 'run;
                };
                *status = Running {
                    status: resumed,
                    next: status.next,
                    in_flight: HashMap::new(),
                };
                checkpoint = next;
                break;
            }
        }
        if let Some(next) = next_eligible_at.take() {
            tokio::time::sleep(Duration::from_millis(
                next.saturating_sub(crate::store::now_ms()).max(0) as u64,
            ))
            .await;
            let Ok(Some(saved)) = context.store.as_ref().unwrap().get(&instance.id).await else {
                break;
            };
            if saved.status != "retry-waiting" {
                break;
            }
            let Some(state) = saved.checkpoint else {
                break;
            };
            // Restored children, expired deadlines and completed routes may
            // require a checkpoint before any new task is dispatched.
            {
                let mut running = context.state.lock().await;
                if running.status != "retry-waiting" || context.begin_attempt().await.is_err() {
                    break;
                }
                running.status = "running";
            }
            checkpoint = state;
        }
        match graph
            .scope
            .execute(&instance.input, checkpoint.clone(), &permits, &context)
            .await
        {
            Ok(NamedOutcome::Completed(value)) => {
                let _ = context.complete(value).await;
                break;
            }
            Ok(NamedOutcome::FixtureFailure(error)) => {
                let _ = context.fail_attempt(None, &error.0).await;
                break;
            }
            Ok(NamedOutcome::Terminal(terminal)) => {
                let _ = context.named_terminal(&terminal).await;
                break;
            }
            Ok(NamedOutcome::InputPending) => break,
            Ok(NamedOutcome::Waiting(wake)) => {
                let mut status = context.state.lock().await;
                let Ok(Some(saved)) = context.store.as_ref().unwrap().get(&instance.id).await
                else {
                    break;
                };
                if !matches!(saved.status.as_str(), "waiting" | "pending" | "running") {
                    break;
                }
                let Some(next) = saved.checkpoint else {
                    break;
                };
                status.status = if saved.status == "pending" {
                    "pending"
                } else if saved.status == "running" {
                    "running"
                } else {
                    "waiting"
                };
                checkpoint = next;
                wake_at_ms = (saved.status == "waiting").then_some(wake);
            }
            Err(error) => {
                let Ok(Some(next)) = context.fail_attempt(graph.retry.as_ref(), &error).await
                else {
                    break;
                };
                next_eligible_at = Some(next);
            }
        }
    }
}

enum Finished<D: GraphData> {
    Ai(crate::compiled_graph::ai::Ticket),
    Task(crate::compiled_graph::Completion<D, ()>),
    Http(
        Result<
            crate::compiled_graph::http::ResultTicket<D>,
            crate::outbound::outcome::FixtureFailure,
        >,
    ),
}

struct ReadyWork<'a, D: GraphData> {
    path: Vec<u64>,
    activation: u64,
    input: &'a D::Value,
    graph: &'a GraphDefinition<D>,
    state: &'a LiveState<D>,
    cancel: Cancel,
    http: Option<&'a crate::outbound::Http<D>>,
    ai: bool,
}

fn collect_ready<'a, D: GraphData>(
    graph: &'a GraphDefinition<D>,
    input: &'a D::Value,
    state: &'a LiveState<D>,
    path: &[u64],
    definitions: &'a Definitions<D>,
    work: &mut Vec<ReadyWork<'a, D>>,
) -> Result<(), String> {
    for (activation, name) in graph.ready_activations(state) {
        let node = graph
            .nodes
            .iter()
            .find(|node| node.name == name)
            .ok_or("unknown task node")?;
        if let GraphNodeKind::Subprocess { process, .. } = &node.kind {
            let child = compiled_child(graph, process, definitions)?;
            let nested = state
                .children
                .get(&activation)
                .ok_or("missing child activation")?;
            if nested.next_eligible_at_ms.is_some() {
                continue;
            }
            let mut child_path = path.to_vec();
            child_path.push(activation);
            collect_ready(
                child,
                &nested.input,
                &nested.checkpoint,
                &child_path,
                definitions,
                work,
            )?;
            continue;
        }
        let http = match &node.kind {
            GraphNodeKind::Http(call) => Some(call),
            _ => None,
        };
        if http.is_some()
            && state
                .http_waits()
                .any(|(id, at)| id == activation && at > crate::store::now_ms())
        {
            continue;
        }
        let cancel = match &node.kind {
            GraphNodeKind::InputRequest { .. } => continue,
            GraphNodeKind::TaskWithCancel(_, cancel) => cancel.clone(),
            _ => Arc::new(|| {}) as Cancel,
        };
        work.push(ReadyWork {
            path: path.to_vec(),
            activation,
            input,
            graph,
            state,
            cancel,
            http,
            ai: matches!(node.kind, GraphNodeKind::Ai(_)),
        });
    }
    Ok(())
}

#[cfg(any(test, feature = "local-persistence"))]
pub(super) fn input_pending<D: GraphData>(
    graph: &GraphDefinition<D>,
    input: &D::Value,
    checkpoint: &LiveState<D>,
    definitions: &Definitions<D>,
) -> Result<bool, String> {
    if checkpoint.requests().is_empty()
        || nested_pending(graph, checkpoint, definitions)?
        || nested_wake(graph, checkpoint, definitions)?.is_some()
    {
        return Ok(false);
    }
    let mut work = Vec::new();
    collect_ready(graph, input, checkpoint, &[], definitions, &mut work)?;
    Ok(work.is_empty())
}

fn child_deadline<V, F>(
    mut state: &crate::compiled_graph::Checkpoint<V, F>,
    path: &[u64],
) -> Option<i64> {
    let mut deadline = None;
    for id in path {
        let Some(child) = state.children.get(id) else {
            return Some(i64::MIN);
        };
        deadline = deadline.into_iter().chain(child.deadline_at_ms).min();
        state = &child.checkpoint;
    }
    deadline
}

// Reload replies without spending a retry if another writer won the race.
async fn publish_transition(context: &Context, snapshot: &GraphCheckpoint) -> Result<bool, String> {
    match context.checkpoint(snapshot).await {
        Err(error) if error == crate::store::REPLY_WON => Ok(false),
        result => result.map(|()| true),
    }
}

pub(super) async fn execute_named<D: GraphData>(
    graph: &GraphDefinition<D>,
    input: &D::Value,
    mut checkpoint: LiveState<D>,
    permits: &Arc<Semaphore>,
    context: &Context,
    definitions: &Definitions<D>,
    (transport, inference): (
        &crate::outbound::Transport,
        &crate::inference::worker::Registry,
    ),
) -> Result<NamedOutcome, String> {
    checkpoint.ensure_supported()?;
    let mut tasks = JoinSet::new();
    let mut in_flight = HashSet::new();
    let mut scopes: HashMap<usize, (Vec<u64>, u64)> = HashMap::new();
    let mut task_ids = HashMap::new();
    let mut deferred = None;
    'drive: loop {
        graph.check_loop_bounds(&mut checkpoint, crate::store::now_ms())?;
        // Only cancel work once the checkpoint replacing it is durable.
        let revoked: Vec<_> = scopes
            .iter()
            .filter_map(|(&key, (path, id))| (!checkpoint.active_work(path, *id)).then_some(key))
            .collect();
        if !revoked.is_empty() {
            let mut running = context.state.lock().await;
            let mut hooks = vec![];
            for key in revoked {
                if let Some(item) = scopes.remove(&key) {
                    in_flight.remove(&item);
                }
                if let Some(hook) = running.in_flight.remove(&key) {
                    hooks.push(hook);
                }
            }
            drop(running);
            for hook in hooks {
                hook();
            }
        }
        let outstanding = checkpoint.requests();
        if !outstanding.is_empty() {
            #[cfg(feature = "local-persistence")]
            let local_answers = if let Some(store) = &context.store {
                store.answers(&context.id).await?
            } else {
                Vec::new()
            };
            #[cfg(not(feature = "local-persistence"))]
            let local_answers: Vec<(String, Value)> = Vec::new();
            #[cfg(feature = "remote-persistence")]
            let remote_answers = if let Some(claim) = &context.claim {
                claim.store.answers(&context.id).await?
            } else {
                Vec::new()
            };
            #[cfg(not(feature = "remote-persistence"))]
            let remote_answers: Vec<(String, Value)> = Vec::new();
            let mut answers = local_answers;
            answers.extend(remote_answers);
            if let Some(index) = answers
                .iter()
                .position(|(id, _)| outstanding.iter().any(|request| request.id == *id))
            {
                let (id, response) = answers.remove(index);
                let mut next = checkpoint.fork();
                for (other, _) in answers {
                    next.inner.mark_answered(&other);
                }
                let ended = complete_request_with_ended(
                    graph,
                    definitions,
                    input,
                    &mut next,
                    &id,
                    response,
                )?;
                let snapshot = next.snapshot()?;
                #[cfg(feature = "local-persistence")]
                if let Some(store) = &context.store {
                    match store.consume_response(&context.id, &id, &snapshot).await {
                        Err(error) if error == crate::store::REPLY_WON => continue 'drive,
                        result => result?,
                    }
                }
                #[cfg(feature = "remote-persistence")]
                if let Some(claim) = &context.claim {
                    match claim
                        .store
                        .consume_response(
                            &context.id,
                            &claim.worker_id,
                            claim.generation,
                            &id,
                            &snapshot,
                        )
                        .await
                    {
                        Err(error) if error == crate::store::REPLY_WON => continue 'drive,
                        Ok(true) => {}
                        Ok(false) => return Err("lost claim before consuming response".into()),
                        Err(error) => return Err(error),
                    }
                }
                signal_child_scopes(context, &ended, &mut scopes, &mut in_flight).await;
                checkpoint = next;
                continue;
            }
        }
        if graph
            .waiting_until(&checkpoint)
            .is_some_and(|at| at <= crate::store::now_ms())
        {
            let mut next = checkpoint.fork();
            graph.resume_due(input, &mut next, crate::store::now_ms())?;
            if !publish_transition(context, &next.snapshot()?).await? {
                continue 'drive;
            }
            checkpoint = next;
            continue;
        }
        let mut next = checkpoint.fork();
        let mut ended = Vec::new();
        if resolve_children(graph, input, &mut next, definitions, &[], &mut ended)? {
            if !publish_transition(context, &next.snapshot()?).await? {
                continue 'drive;
            }
            signal_child_scopes(context, &ended, &mut scopes, &mut in_flight).await;
            checkpoint = next;
            continue;
        }
        if let Some(terminal) = checkpoint.terminal() {
            return Ok(NamedOutcome::Terminal(terminal.clone()));
        }
        if let Some(result) = checkpoint.outcome() {
            return Ok(NamedOutcome::Completed(D::result(
                crate::compiled_graph::End(result),
            )?));
        }
        let mut work = Vec::new();
        collect_ready(graph, input, &checkpoint, &[], definitions, &mut work)?;
        if deferred.is_none()
            && tasks.is_empty()
            && work.is_empty()
            && !nested_pending(graph, &checkpoint, definitions)?
        {
            if let Some(wake) = nested_wake(graph, &checkpoint, definitions)? {
                if !context.wait_until(&checkpoint.snapshot()?, wake).await? {
                    context.checkpoint(&checkpoint.snapshot()?).await?;
                    continue;
                }
                return Ok(NamedOutcome::Waiting(wake));
            }
            if !checkpoint.requests().is_empty() {
                if !context.release_input(&checkpoint.snapshot()?).await? {
                    context.checkpoint(&checkpoint.snapshot()?).await?;
                    continue;
                }
                return Ok(NamedOutcome::InputPending);
            }
        }
        // Detect contention before the first reservation, even when there
        // is only one permit or the provider replies immediately.
        #[cfg(feature = "mock-http")]
        if let crate::outbound::Transport::Mock(mock) = transport
            && work
                .iter()
                .filter(|item| item.http.is_some())
                .nth(1)
                .is_some()
        {
            let mut sequences = HashSet::new();
            for item in &work {
                if let Some(call) = item.http
                    && let Ok(request) = call.prepare(
                        item.input,
                        item.graph.activation_values(item.state, item.activation)?,
                        true,
                    )
                    && let Some((sequence, location)) = mock.sequence(&request)
                    && !sequences.insert(sequence)
                {
                    return Ok(NamedOutcome::FixtureFailure(
                        crate::outbound::outcome::FixtureFailure(mock.record_failure(
                            context.id.clone(),
                            format!(
                                "mock {}: {location}: concurrent calls to a shared mock sequence",
                                request.peer
                            ),
                        )),
                    ));
                }
            }
        }
        for ReadyWork {
            path,
            activation,
            input: child_input,
            graph: owner,
            state: live,
            cancel,
            http,
            ai,
        } in work
        {
            if deferred.is_some() {
                break;
            }
            if in_flight.contains(&(path.clone(), activation)) {
                continue;
            }
            let permit = match permits.clone().try_acquire_owned() {
                Ok(permit) => permit,
                Err(tokio::sync::TryAcquireError::NoPermits)
                    if tasks.is_empty() && !nested_pending(graph, &checkpoint, definitions)? =>
                {
                    if let Some(wake) = future_wake(graph, &checkpoint, definitions)? {
                        tokio::select! {
                            permit = permits.clone().acquire_owned() => permit.map_err(|error| error.to_string())?,
                            _ = tokio::time::sleep(Duration::from_millis(wake.saturating_sub(crate::store::now_ms()).max(0) as u64)) => continue 'drive,
                        }
                    } else {
                        permits
                            .clone()
                            .acquire_owned()
                            .await
                            .map_err(|error| error.to_string())?
                    }
                }
                Err(tokio::sync::TryAcquireError::NoPermits) => break,
                Err(error) => return Err(error.to_string()),
            };
            // A loop can expire while the worker waits for capacity.
            if owner.elapsed_loop(live, crate::store::now_ms())
                || (checkpoint.has_boundaries()
                    && future_wake(graph, &checkpoint, definitions)?
                        .is_some_and(|wake| wake <= crate::store::now_ms()))
            {
                continue 'drive;
            }

            let mut state = context.state.lock().await;
            if !matches!(state.status, "pending" | "running" | "retry-waiting") {
                return Err("instance cancelled".into());
            }
            if matches!(state.status, "pending" | "retry-waiting") {
                #[cfg(feature = "local-persistence")]
                context.begin_attempt().await?;
                state.status = "running";
            }
            if http.is_some() || ai {
                drop(state);
                let mut next = checkpoint.fork();
                let target = nested_state::<D>(&mut next, &path)?;
                enum Dispatch<D: GraphData> {
                    Http(crate::compiled_graph::http::Dispatch<D>),
                    Ai(crate::compiled_graph::ai::Dispatch),
                }
                let dispatch = if ai {
                    owner
                        .reserve_ai(child_input, target, activation, &context.id, inference)
                        .await
                        .map(|d| d.map(Dispatch::Ai))
                } else {
                    owner
                        .reserve_http(child_input, target, activation, &context.id, transport)
                        .map(|d| d.map(Dispatch::Http))
                };
                #[cfg(feature = "mock-inference")]
                let mut dispatch = dispatch;
                #[cfg(feature = "mock-inference")]
                if let Ok(Some(Dispatch::Ai(call))) = &mut dispatch
                    && let crate::outbound::Transport::Mock(mock) = transport
                    && let Err(error) = call.plan(mock, &context.id, &mut next.inner.ai_scripts)
                {
                    return Ok(NamedOutcome::FixtureFailure(
                        crate::outbound::outcome::FixtureFailure(
                            mock.record_failure(context.id.clone(), error),
                        ),
                    ));
                }
                if dispatch.is_ok() {
                    if !publish_transition(context, &next.snapshot()?).await? {
                        continue 'drive;
                    }
                    checkpoint = next;
                }
                // Route a committed unhandled failure through the ordinary
                // child retry machinery without reserving another attempt.
                if let Some(dispatch) = dispatch.transpose() {
                    let deadline = context
                        .http_deadline()
                        .await?
                        .into_iter()
                        .chain(child_deadline(&checkpoint, &path))
                        .min();
                    // Cancellation and lost claims must be observable while
                    // the reservation write is pending. Register the hook under
                    // the same lock as this final lifecycle check.
                    let mut state = context.state.lock().await;
                    if state.status != "running" {
                        return Err("instance cancelled".into());
                    }
                    let key = state.next;
                    state.next += 1;
                    in_flight.insert((path.clone(), activation));
                    scopes.insert(key, (path, activation));
                    let send = async move {
                        let _permit = permit;
                        let result = match dispatch {
                            Ok(Dispatch::Http(call)) => {
                                Ok(Finished::Http(call.send(deadline).await))
                            }
                            Ok(Dispatch::Ai(call)) => Ok(Finished::Ai(call.send(deadline).await)),
                            Err(error) => Err(error),
                        };
                        (key, result)
                    };
                    // A spawned provider checks the same absolute deadline
                    // and retry window as the worker that reserved it.
                    #[cfg(feature = "remote-persistence")]
                    let send = crate::store::inherit_clock(send);
                    let handle = tasks.spawn(send);
                    task_ids.insert(handle.id(), key);
                    state
                        .in_flight
                        .insert(key, Arc::new(move || handle.abort()));
                }
                // Recollect from the committed snapshot before reserving a sibling.
                continue 'drive;
            }
            let work = owner.bind_work::<()>(child_input, live, activation, path.clone(), None)?;
            let key = state.next;
            state.next += 1;
            state.in_flight.insert(key, cancel);
            drop(state);
            in_flight.insert((path.clone(), activation));
            scopes.insert(key, (path.clone(), activation));
            if work.asynchronous() {
                let handle = tasks.spawn(async move {
                    let _permit = permit;
                    (key, work.execute_async().await.map(Finished::Task))
                });
                task_ids.insert(handle.id(), key);
                let abort: Cancel = Arc::new(move || handle.abort());
                let mut state = context.state.lock().await;
                if state.status == "running" {
                    state.in_flight.insert(key, abort);
                } else {
                    abort();
                }
            } else {
                let handle = tasks.spawn_blocking(move || {
                    let _permit = permit;
                    (key, work.execute().map(Finished::Task))
                });
                task_ids.insert(handle.id(), key);
            }
        }
        let completed = if let Some(done) = deferred.take() {
            done
        } else if nested_pending(graph, &checkpoint, definitions)? {
            if let Some(done) = tasks.try_join_next_with_id() {
                done
            } else {
                let mut state = context.state.lock().await;
                if !matches!(state.status, "pending" | "running" | "retry-waiting") {
                    return Err("instance cancelled".into());
                }
                if matches!(state.status, "pending" | "retry-waiting") {
                    #[cfg(feature = "local-persistence")]
                    context.begin_attempt().await?;
                    state.status = "running";
                }
                let mut next = checkpoint.fork();
                resume_nested_pending(graph, input, &mut next, definitions)?;
                if !publish_transition(context, &next.snapshot()?).await? {
                    continue 'drive;
                }
                checkpoint = next;
                drop(state);
                tokio::task::yield_now().await;
                continue;
            }
        } else if let Some(wake) = future_wake(graph, &checkpoint, definitions)? {
            tokio::select! {
                done = tasks.join_next_with_id() => done.ok_or("graph has no ready tasks")?,
                _ = context.response_notified() => continue 'drive,
                _ = tokio::time::sleep(Duration::from_millis(wake.saturating_sub(crate::store::now_ms()).max(0) as u64)) => continue 'drive,
            }
        } else {
            tokio::select! {
                done = tasks.join_next_with_id() => done.ok_or("graph has no ready tasks")?,
                _ = context.response_notified() => continue 'drive,
            }
        };
        // A task and its wake can become ready together. Keep the ticket until
        // eligible timers have been committed and revoked scopes reconciled.
        if checkpoint.has_boundaries()
            && future_wake(graph, &checkpoint, definitions)?
                .is_some_and(|at| at <= crate::store::now_ms())
        {
            deferred = Some(completed);
            continue 'drive;
        }
        let (task_id, (key, result)) = match completed {
            Ok(completed) => completed,
            Err(error) => {
                let key = task_ids.remove(&error.id());
                if key.is_some_and(|key| !scopes.contains_key(&key)) {
                    continue;
                }
                return Err(error.to_string());
            }
        };
        task_ids.remove(&task_id);
        let Some((path, activation)) = scopes.remove(&key) else {
            continue;
        };
        in_flight.remove(&(path.clone(), activation));
        let mut state = context.state.lock().await;
        state.in_flight.remove(&key);
        if state.status != "running" {
            return Err("instance cancelled".into());
        }
        drop(state);
        let mut current_graph = graph;
        if child_deadline(&checkpoint, &path).is_some_and(|at| at <= crate::store::now_ms()) {
            continue 'drive;
        }
        let mut current_input = input;
        let mut current_state = &checkpoint;
        let mut graphs = vec![graph];
        for id in &path {
            let child = current_state
                .children
                .get(id)
                .ok_or("missing child activation")?;
            current_graph = compiled_child(current_graph, &child.process, definitions)?;
            graphs.push(current_graph);
            current_input = &child.input;
            current_state = &child.checkpoint;
        }
        if current_graph.elapsed_loop(current_state, crate::store::now_ms()) {
            continue 'drive;
        }
        let result = match result {
            Ok(value) => value,
            Err(error) => {
                for depth in (1..=path.len()).rev() {
                    let Some(policy) = graphs[depth].retry.as_ref() else {
                        continue;
                    };
                    let mut next = checkpoint.fork();
                    let child = nested_state::<D>(&mut next, &path[..depth - 1])?
                        .inner
                        .children
                        .get_mut(&path[depth - 1])
                        .ok_or("missing child activation")?;
                    let now = crate::store::now_ms();
                    let first = *child.first_failure_at_ms.get_or_insert(now);
                    if let Some(wake) = next_retry_at(policy, child.attempt, first, now) {
                        child.next_eligible_at_ms = Some(wake);
                        child.checkpoint.inner.supersede_work();
                        signal_child_scopes(
                            context,
                            &[path[..depth].to_vec()],
                            &mut scopes,
                            &mut in_flight,
                        )
                        .await;
                        if !publish_transition(context, &next.snapshot()?).await? {
                            continue 'drive;
                        }
                        checkpoint = next;
                        continue 'drive;
                    }
                }
                return Err(error);
            }
        };
        let mut next = checkpoint.fork();
        let target = nested_state::<D>(&mut next, &path)?;
        // If a reply commits first, retry publication against the winning
        // state without executing the task or contacting the provider again.
        let retry = if checkpoint.has_boundaries() && !outstanding.is_empty() {
            match &result {
                Finished::Task(ticket) => Some(Finished::Task(ticket.retry_copy())),
                Finished::Http(Ok(ticket)) => Some(Finished::Http(Ok(ticket.retry_copy()))),
                _ => None,
            }
        } else {
            None
        };
        let mut defer = |result| {
            scopes.insert(key, (path.clone(), activation));
            in_flight.insert((path.clone(), activation));
            deferred = Some(Ok((task_id, (key, Ok(result)))));
        };
        match result {
            Finished::Task(result) => current_graph.accept(target, &path, result)?,
            Finished::Ai(result) => {
                let (_node, _observation, written) = current_graph
                    .accept_ai(
                        current_input,
                        target,
                        activation,
                        &result,
                        &context.id,
                        inference,
                    )
                    .await?;
                let activation_key =
                    crate::compiled_graph::ai::activation_key(path.iter().copied(), activation);
                if next
                    .inner
                    .inference
                    .insert(activation_key.clone(), _observation)
                    .is_some()
                {
                    inference.discard(&written).await;
                    return Err("duplicate AI observation".into());
                }
                let snapshot = match next.snapshot() {
                    Ok(snapshot) => snapshot,
                    Err(error) => {
                        inference.discard(&written).await;
                        return Err(error);
                    }
                };
                let committed = context.try_checkpoint(&snapshot).await;
                if matches!(&committed, Err(error) if error==crate::store::REPLY_WON) {
                    inference.discard(&written).await;
                    defer(Finished::Ai(result));
                    continue 'drive;
                }
                inference.settle(&written, committed).await?;
                #[cfg(feature = "logging")]
                _observation.committed(&context.id, _node, &activation_key);
                checkpoint = next;
                continue 'drive;
            }
            Finished::Http(Err(error)) => return Ok(NamedOutcome::FixtureFailure(error)),
            Finished::Http(Ok(result)) => current_graph.accept_http(
                current_input,
                target,
                activation,
                &context.id,
                transport,
                result,
            )?,
        }
        let mut ended = Vec::new();
        let advanced = !next.has_boundaries()
            && resolve_children(graph, input, &mut next, definitions, &[], &mut ended)?;
        if tasks.is_empty()
            && !advanced
            && !next.has_boundaries()
            && !nested_pending(graph, &next, definitions)?
        {
            let mut work = Vec::new();
            collect_ready(graph, input, &next, &[], definitions, &mut work)?;
            if work.is_empty() {
                if let Some(wake) = nested_wake(graph, &next, definitions)? {
                    if !context.wait_until(&next.snapshot()?, wake).await? {
                        if !publish_transition(context, &next.snapshot()?).await? {
                            continue 'drive;
                        }
                        checkpoint = next;
                        continue;
                    }
                    return Ok(NamedOutcome::Waiting(wake));
                }
                if !next.requests().is_empty() {
                    if !context.release_input(&next.snapshot()?).await? {
                        if !publish_transition(context, &next.snapshot()?).await? {
                            continue 'drive;
                        }
                        checkpoint = next;
                        continue;
                    }
                    return Ok(NamedOutcome::InputPending);
                }
            }
        }
        if !publish_transition(context, &next.snapshot()?).await? {
            if let Some(result) = retry {
                defer(result);
            }
            continue 'drive;
        }
        signal_child_scopes(context, &ended, &mut scopes, &mut in_flight).await;
        checkpoint = next;
    }
}
