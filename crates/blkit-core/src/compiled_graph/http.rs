//! HTTP work has a durable identity across attempts. Only an executor that
//! successfully wrote a fresh reservation gets the corresponding send ticket.
use super::*;
use crate::outbound::outcome::Failure;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum Phase {
    Ready,
    Active(Box<Intent>),
    Failed(Failure),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Intent {
    operation: String,
    activation: u64,
    node: String,
    first_ms: i64,
    reserved_ms: i64,
    ordinal: u32,
    unresolved: bool,
    phase: AttemptPhase,
    fingerprint: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum AttemptPhase {
    Reserved,
    Waiting {
        observed_ms: i64,
        eligible_ms: i64,
        failure: Failure,
    },
}

#[cfg(feature = "worker")]
mod executor {
    use super::*;
    use crate::outbound::{
        Attempt, BODY_LIMIT, Http, Reply, Request, Transport, URL_LIMIT, outcome::classify,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    const INVALID: &str = "HTTP reservation or destination mismatch";

    impl Transport {
        fn origin(&self, _service: crate::outbound::Service) -> Result<&str, String> {
            match self {
                Self::Disabled => Err("HTTP requires a configured worker".into()),
                #[cfg(feature = "outbound-http")]
                Self::Live(live) => live.origin(_service),
                #[cfg(feature = "mock-http")]
                Self::Mock(_) => Ok("mock://offline"),
            }
        }
        fn mocked(&self) -> bool {
            match self {
                #[cfg(feature = "mock-http")]
                Self::Mock(_) => true,
                _ => false,
            }
        }
        async fn send(&self, _attempt: Attempt) -> Reply {
            match self {
                Self::Disabled => Reply::Configuration,
                #[cfg(feature = "outbound-http")]
                Self::Live(live) => live.send(_attempt).await,
                #[cfg(feature = "mock-http")]
                Self::Mock(mock) => {
                    tokio::time::timeout(_attempt.request.timeout, mock.send(_attempt))
                        .await
                        .unwrap_or(Reply::Timeout(None))
                }
            }
        }
    }

    fn eligible(request: &Request, intent: &Intent, now: i64) -> Option<i64> {
        if request.body.is_some() && !request.provider {
            return None;
        }
        retry_time(
            request.retry.as_ref()?,
            intent.first_ms,
            intent.ordinal,
            now,
        )
    }

    fn retry_time(
        policy: &crate::RetryPolicy,
        first_ms: i64,
        ordinal: u32,
        now: i64,
    ) -> Option<i64> {
        let scale = 1i64.checked_shl(ordinal.checked_sub(1)?)?;
        let delay = i64::try_from(policy.retry_delay.as_millis())
            .ok()?
            .checked_mul(scale)?;
        let wake = now.checked_add(delay)?;
        let end = first_ms.checked_add(i64::try_from(policy.retry_for.as_millis()).ok()?)?;
        (delay > 0 && ordinal <= policy.max_retries && wake < end).then_some(wake)
    }

    #[test]
    fn retry_clock_bounds() {
        let mut policy = crate::RetryPolicy {
            max_retries: 2,
            retry_for: Duration::from_millis(100),
            retry_delay: Duration::from_millis(10),
            backoff: "exponential",
        };
        assert_eq!(retry_time(&policy, 50, 1, 60), Some(70));
        assert_eq!(retry_time(&policy, 50, 2, 129), Some(149));
        assert_eq!(retry_time(&policy, 50, 2, 130), None);
        assert_eq!(retry_time(&policy, 50, 3, 60), None);
        policy.max_retries = u32::MAX;
        for ordinal in [0, 62, 64, 65, u32::MAX] {
            assert_eq!(retry_time(&policy, 50, ordinal, 60), None);
        }
        assert_eq!(retry_time(&policy, i64::MAX - 15, 1, i64::MAX - 12), None);
        assert_eq!(retry_time(&policy, 50, 1, i64::MAX - 2), None);
    }

    impl Intent {
        fn digest<V, F>(
            &self,
            instance: &str,
            state: &Checkpoint<V, F>,
            token: &Activation<V, F>,
            request: &Request,
            origin: &str,
        ) -> Result<[u8; 32], String> {
            // Frame variable-length fields with serde. The payload is already
            // canonical and bounded, so hash its exact bytes last without copies.
            let retry = request.retry.as_ref().map(|p| {
                (
                    p.max_retries,
                    p.retry_delay.as_millis(),
                    p.retry_for.as_millis(),
                    p.backoff,
                )
            });
            let identity = (
                &state.identity,
                instance,
                &state.owner,
                token.id,
                &token.node,
                &token.incoming,
                &token.path,
            );
            let policy = (
                origin,
                request.service.name,
                request.service.bearer,
                request.path,
                &request.query,
                request.body.is_some(),
                request.provider,
                request.timeout.as_millis(),
                retry,
            );
            let attempt = (
                &self.operation,
                self.ordinal,
                self.first_ms,
                self.reserved_ms,
                self.unresolved,
                &self.phase,
            );
            let mut hash = Sha256::new();
            hash.update(serde_json::to_vec(&(identity, policy, attempt)).map_err(|_| INVALID)?);
            if let Some(body) = &request.body {
                hash.update(body);
            }
            Ok(hash.finalize().into())
        }

        fn validate<V, F>(
            &self,
            instance: &str,
            state: &Checkpoint<V, F>,
            token: &Activation<V, F>,
            request: &Request,
            origin: &str,
        ) -> Result<(), String> {
            if self.activation != token.id
                || self.node != token.node
                || self.ordinal == 0
                || self.ordinal - 1 > request.retry.as_ref().map_or(0, |r| r.max_retries)
                || self.first_ms <= 0
                || self.reserved_ms < self.first_ms
                || (self.ordinal == 1 && self.first_ms != self.reserved_ms)
                || uuid::Uuid::parse_str(&self.operation).is_err()
                || self.fingerprint != self.digest(instance, state, token, request, origin)?
            {
                return Err(INVALID.into());
            }
            if let AttemptPhase::Waiting {
                observed_ms,
                eligible_ms,
                failure,
            } = self.phase
                && (!failure.retryable
                    || observed_ms < self.reserved_ms
                    || eligible(request, self, observed_ms) != Some(eligible_ms))
            {
                return Err(INVALID.into());
            }
            Ok(())
        }
    }

    pub(crate) struct Dispatch<D: GraphData> {
        attempt: Attempt,
        execution: Arc<()>,
        decode: crate::outbound::Decode<D::Output<Task>>,
        transport: Transport,
        retry_limit: Option<(i64, Failure)>,
        unresolved: bool,
    }

    pub(crate) struct ResultTicket<D: GraphData> {
        operation: String,
        ordinal: u32,
        execution: Arc<()>,
        result: Result<D::Value, Failure>,
    }

    impl<D: GraphData> ResultTicket<D> {
        pub(crate) fn retry_copy(&self) -> Self {
            Self {
                operation: self.operation.clone(),
                ordinal: self.ordinal,
                execution: self.execution.clone(),
                result: self.result.clone(),
            }
        }
    }

    impl<D: GraphData> Dispatch<D> {
        pub(crate) async fn send(
            mut self,
            deadline: Option<i64>,
        ) -> Result<ResultTicket<D>, crate::outbound::outcome::FixtureFailure> {
            let operation = self.attempt.operation.clone();
            let ordinal = self.attempt.ordinal;
            if let Some(at) = deadline {
                let now = crate::store::now_ms();
                if now >= at {
                    // Deadline routing belongs to the enclosing process.
                    // Its checkpoint fence will discard this late completion.
                    return Ok(ResultTicket {
                        operation,
                        ordinal,
                        execution: self.execution,
                        result: Err(Failure {
                            reason: crate::outbound::outcome::Reason::Timeout,
                            status: None,
                            uncertain: false,
                            retryable: false,
                        }),
                    });
                }
                self.attempt.request.timeout = self
                    .attempt
                    .request
                    .timeout
                    .min(Duration::from_millis(at.abs_diff(now)));
            }
            // Storage latency counts against the absolute retry window.
            if let Some((end, failure)) = self.retry_limit {
                let now = crate::store::now_ms();
                if now >= end {
                    return Ok(ResultTicket {
                        operation,
                        ordinal,
                        execution: self.execution,
                        result: Err(Failure {
                            retryable: false,
                            ..failure
                        }),
                    });
                }
                self.attempt.request.timeout = self
                    .attempt
                    .request
                    .timeout
                    .min(Duration::from_millis(end.abs_diff(now)));
            }
            let post = self.attempt.request.body.is_some();
            let timeout = self.attempt.request.timeout;
            let start = std::time::Instant::now();
            #[cfg(feature = "logging")]
            let log = (self.attempt.instance.clone(), self.attempt.request.peer);
            let reply = self.transport.send(self.attempt).await;
            let status = match &reply {
                Reply::Response { status, .. } => Some(*status),
                _ => None,
            };
            let mut result = classify(reply, post, self.unresolved, |bytes| (self.decode)(bytes))?;
            if status.is_some_and(|s| (200..300).contains(&s)) && start.elapsed() >= timeout {
                result = classify(
                    Reply::Timeout(status),
                    post,
                    self.unresolved,
                    |_| unreachable!(),
                )?;
            }
            #[cfg(feature = "logging")]
            tracing::info!(instance=%log.0,node=log.1,attempt=ordinal,elapsed_ms=start.elapsed().as_millis() as u64,
            reason=result.as_ref().err().map_or("success",|e|e.reason.code()),status=?result.as_ref().err().and_then(|e|e.status).or(status),"HTTP attempt");
            Ok(ResultTicket {
                operation,
                ordinal,
                execution: self.execution,
                result: result.map(Into::into),
            })
        }
    }

    impl<D: GraphData> GraphDefinition<D> {
        fn http_node(&self, node: &str) -> Result<&Http<D>, String> {
            self.nodes
                .iter()
                .find_map(|n| match &n.kind {
                    GraphNodeKind::Http(call) if node == n.name && call.node == node => Some(call),
                    _ => None,
                })
                .ok_or_else(|| INVALID.into())
        }

        pub(crate) fn validate_http(
            &self,
            input: &D::Value,
            state: &LiveState<D>,
            instance: &str,
            transport: &Transport,
            definitions: &Definitions<D>,
        ) -> Result<(), String> {
            for token in state
                .ready
                .iter()
                .chain(&state.pending)
                .chain(state.closed_activations())
            {
                if let Role::Http(Phase::Active(intent)) = &token.role {
                    let call = self.http_node(&token.node)?;
                    let request = call
                        .prepare(input, &token.values, transport.mocked())
                        .map_err(|_| INVALID)?;
                    intent.validate(
                        instance,
                        state,
                        token,
                        &request,
                        transport.origin(call.service)?,
                    )?;
                }
            }
            for child in state.children.values() {
                let key = (
                    self.namespace.into(),
                    self.version.into(),
                    child.process.clone(),
                );
                let graph = definitions.get(&key).ok_or(INVALID)?;
                graph.validate_http(
                    &child.input,
                    &child.checkpoint,
                    instance,
                    transport,
                    definitions,
                )?;
            }
            Ok(())
        }

        pub(crate) fn reserve_http(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            id: u64,
            instance: &str,
            transport: &Transport,
        ) -> Result<Option<Dispatch<D>>, String> {
            let index = state.ready.iter().position(|t| t.id == id).ok_or(INVALID)?;
            let token = &state.ready[index];
            let Role::Http(phase) = &token.role else {
                return Err(INVALID.into());
            };
            if let Phase::Failed(error) = phase {
                return Err(error.message());
            }
            let call = self.http_node(&token.node)?;
            let origin = transport.origin(call.service)?;
            let prepared = call.prepare(input, &token.values, transport.mocked());
            let request = match prepared {
                Ok(r)
                    if r.service == call.service
                        && token.node == r.peer
                        && r.namespace == self.namespace
                        && r.version == self.version =>
                {
                    r
                }
                Err(e) if e == "request_limit" && matches!(phase, Phase::Ready) => {
                    self.http_failure(
                        input,
                        state,
                        id,
                        Failure {
                            reason: crate::outbound::outcome::Reason::RequestLimit,
                            status: None,
                            uncertain: false,
                            retryable: false,
                        },
                    )?;
                    return Ok(None);
                }
                _ => return Err(INVALID.into()),
            };
            let now = crate::store::now_ms();
            let mut retry_limit = None;
            let mut intent = match phase {
                Phase::Ready => {
                    if origin.len()
                        + request.path.len()
                        + request.query.len()
                        + usize::from(!request.query.is_empty())
                        > URL_LIMIT
                        || request
                            .body
                            .as_ref()
                            .is_some_and(|body| body.len() > BODY_LIMIT)
                    {
                        self.http_failure(
                            input,
                            state,
                            id,
                            Failure {
                                reason: crate::outbound::outcome::Reason::RequestLimit,
                                status: None,
                                uncertain: false,
                                retryable: false,
                            },
                        )?;
                        return Ok(None);
                    }
                    Intent {
                        operation: uuid::Uuid::new_v4().to_string(),
                        activation: id,
                        node: token.node.clone(),
                        ordinal: 1,
                        first_ms: now,
                        reserved_ms: now,
                        unresolved: false,
                        phase: AttemptPhase::Reserved,
                        fingerprint: [0; 32],
                    }
                }
                Phase::Active(saved) => {
                    saved.validate(instance, state, token, &request, origin)?;
                    let AttemptPhase::Waiting {
                        eligible_ms,
                        failure,
                        ..
                    } = saved.phase
                    else {
                        // No live ticket survived. Count the reservation as possibly sent.
                        let failure = Failure {
                            reason: crate::outbound::outcome::Reason::Connection,
                            status: None,
                            uncertain: request.body.is_some(),
                            retryable: true,
                        };
                        self.retry_or_finish(input, state, index, instance, transport, failure)?;
                        return Ok(None);
                    };
                    if now < eligible_ms {
                        return Err("HTTP retry is not due".into());
                    }
                    let policy = request.retry.as_ref().ok_or(INVALID)?;
                    let end = saved
                        .first_ms
                        .checked_add(
                            i64::try_from(policy.retry_for.as_millis()).map_err(|_| INVALID)?,
                        )
                        .ok_or(INVALID)?;
                    if now >= end {
                        self.http_failure(input, state, id, failure)?;
                        return Ok(None);
                    }
                    retry_limit = Some((end, failure));
                    let mut next = (**saved).clone();
                    next.ordinal = next.ordinal.checked_add(1).ok_or(INVALID)?;
                    next.reserved_ms = now;
                    next.phase = AttemptPhase::Reserved;
                    next
                }
                Phase::Failed(_) => unreachable!(),
            };
            intent.fingerprint = intent.digest(instance, state, token, &request, origin)?;
            let attempt = Attempt {
                instance: instance.into(),
                operation: intent.operation.clone(),
                ordinal: intent.ordinal,
                request,
            };
            let unresolved = intent.unresolved;
            state.inner.ready[index].role = Role::Http(Phase::Active(Box::new(intent)));
            Ok(Some(Dispatch {
                attempt,
                transport: transport.clone(),
                execution: state.execution.clone(),
                decode: call.decode.clone(),
                retry_limit,
                unresolved,
            }))
        }

        pub(crate) fn accept_http(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            id: u64,
            instance: &str,
            transport: &Transport,
            ticket: ResultTicket<D>,
        ) -> Result<(), String> {
            let index = state.ready.iter().position(|t| t.id == id).ok_or(INVALID)?;
            let Role::Http(Phase::Active(intent)) = &state.ready[index].role else {
                return Err(INVALID.into());
            };
            if !Arc::ptr_eq(&ticket.execution, &state.execution)
                || intent.operation != ticket.operation
                || intent.ordinal != ticket.ordinal
                || !matches!(intent.phase, AttemptPhase::Reserved)
            {
                return Err("stale HTTP result".into());
            }
            match ticket.result {
                Ok(value) => self.complete_value(input, state, id, value),
                Err(failure) => {
                    self.retry_or_finish(input, state, index, instance, transport, failure)
                }
            }
        }

        fn retry_or_finish(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            index: usize,
            instance: &str,
            transport: &Transport,
            failure: Failure,
        ) -> Result<(), String> {
            let token = &state.ready[index];
            let Role::Http(Phase::Active(intent)) = &token.role else {
                return Err(INVALID.into());
            };
            let call = self.http_node(&token.node)?;
            let request = call.prepare(input, &token.values, transport.mocked())?;
            let observed_ms = crate::store::now_ms().max(intent.reserved_ms);
            if failure.retryable
                && let Some(eligible_ms) = eligible(&request, intent, observed_ms)
            {
                let mut next = intent.clone();
                next.phase = AttemptPhase::Waiting {
                    observed_ms,
                    eligible_ms,
                    failure,
                };
                next.unresolved = failure.uncertain;
                next.fingerprint = next.digest(
                    instance,
                    state,
                    token,
                    &request,
                    transport.origin(call.service)?,
                )?;
                state.inner.ready[index].role = Role::Http(Phase::Active(next));
                Ok(())
            } else {
                self.http_failure(input, state, token.id, failure)
            }
        }

        fn http_failure(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            id: u64,
            failure: Failure,
        ) -> Result<(), String> {
            let index = state.ready.iter().position(|t| t.id == id).ok_or(INVALID)?;
            let name = &state.ready[index].node;
            let Some(link) =
                self.error_link(name, failure.route(), failure.reason.code(), failure.status)?
            else {
                // Keep the final failure in the checkpoint. A process retry will
                // surface the same error without issuing another business call.
                state.inner.ready[index].role = Role::Http(Phase::Failed(failure));
                return Ok(());
            };
            let call = self.http_node(name)?;
            let value: D::Value = (call.diagnostic)(failure.reason.code(), failure.status).into();
            let mut token = state.inner.ready.remove(index);
            state
                .inner
                .history
                .insert(id, (token.node.clone(), value.clone()));
            D::put(&mut token.values, &token.node, value.clone())?;
            D::put(&mut state.inner.completed, &token.node, value)?;
            state.inner.close(token.id);
            self.enter(input, state, link, token.path, token.values, &mut 64)
        }
    }

    impl<V, F> Checkpoint<V, F> {
        pub(crate) fn http_waits(&self) -> impl Iterator<Item = (u64, i64)> + '_ {
            self.ready.iter().filter_map(|token| {
                if let Role::Http(Phase::Active(intent)) = &token.role
                    && let AttemptPhase::Waiting { eligible_ms, .. } = intent.phase
                {
                    return Some((token.id, eligible_ms));
                }
                None
            })
        }
    }
}

#[cfg(feature = "worker")]
pub(crate) use executor::{Dispatch, ResultTicket};
