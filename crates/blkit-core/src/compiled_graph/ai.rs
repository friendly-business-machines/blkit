//! Only a newly committed reservation may create a dispatch ticket.
use super::*;
use crate::inference::Reason;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) enum Phase {
    Ready,
    Reserved(Box<Reservation>),
    Failed(Reason),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reservation {
    operation: String,
    destination: [u8; 32],
    request: [u8; 32],
    fingerprint: [u8; 32],
}

#[cfg(feature = "worker")]
pub(crate) use executor::{Dispatch, Ticket};

#[cfg(feature = "worker")]
pub(crate) fn activation_key(path: impl Iterator<Item = u64>, id: u64) -> String {
    path.chain(std::iter::once(id))
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(feature = "worker")]
mod executor {
    use super::*;
    use crate::inference::{
        Bound, FileRef, Inference, Observation,
        worker::{Adapter, Registry, Reply, Request},
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    const INVALID: &str = "AI reservation or producer mismatch";
    fn digest(value: &impl Serialize) -> Result<[u8; 32], String> {
        Ok(Sha256::digest(serde_json::to_vec(value).map_err(|_| INVALID)?).into())
    }

    impl Reservation {
        fn fingerprint<V, F>(
            &self,
            instance: &str,
            state: &Checkpoint<V, F>,
            token: &Activation<V, F>,
            contract: &crate::inference::Contract,
            bound: [u8; 32],
        ) -> Result<[u8; 32], String> {
            digest(&(
                "blkit.ai.v1",
                instance,
                &state.identity,
                &state.owner,
                token.id,
                &token.node,
                &token.incoming,
                &token.path,
                &self.operation,
                self.destination,
                self.request,
                contract,
                bound,
            ))
        }
    }

    pub(crate) struct Dispatch {
        #[cfg(feature = "mock-inference")]
        script: Option<crate::outbound::mock::inference::Plan>,
        adapter: Arc<dyn Adapter>,
        request: Request,
        timeout: Duration,
        ticket: Ticket,
    }

    pub(crate) struct Ticket {
        operation: String,
        execution: Arc<()>,
        limit: usize,
        reply: Reply,
    }

    impl Dispatch {
        #[cfg(feature = "mock-inference")]
        pub(crate) fn plan(
            &mut self,
            mock: &Arc<crate::outbound::mock::Mock>,
            instance: &str,
            cursors: &mut BTreeMap<String, usize>,
        ) -> Result<(), String> {
            self.script = Some(mock.plan(&self.request, instance, cursors)?);
            Ok(())
        }
        pub(crate) async fn send(mut self, deadline: Option<i64>) -> Ticket {
            let mut timeout = self.timeout;
            if let Some(at) = deadline {
                let now = crate::store::now_ms();
                if at <= now {
                    return self.ticket;
                }
                timeout = timeout.min(Duration::from_millis(at.abs_diff(now)));
            }
            let send = async {
                #[cfg(feature = "mock-inference")]
                if let Some(plan) = self.script {
                    return plan.send(&self.ticket.operation).await;
                }
                self.adapter.send(self.request).await
            };
            self.ticket.reply = tokio::time::timeout(timeout, send)
                .await
                .unwrap_or_else(|_| Reply::error(Reason::Timeout, None));
            self.ticket
        }
    }

    impl<D: GraphData> GraphDefinition<D> {
        fn ai_node(&self, node: &str) -> Result<&Inference<D>, String> {
            self.nodes
                .iter()
                .find_map(|n| match &n.kind {
                    GraphNodeKind::Ai(call)
                        if n.name == node
                            && call.node() == node
                            && call.contract().namespace == self.namespace
                            && call.contract().version == self.version =>
                    {
                        Some(call)
                    }
                    _ => None,
                })
                .ok_or_else(|| INVALID.into())
        }

        pub(crate) fn validate_ai(
            &self,
            input: &D::Value,
            state: &LiveState<D>,
            instance: &str,
            definitions: &Definitions<D>,
            observations: &BTreeMap<String, Observation>,
        ) -> Result<(), String> {
            for token in state
                .ready
                .iter()
                .chain(&state.pending)
                .chain(state.closed_activations())
            {
                let Role::Ai(phase) = &token.role else {
                    continue;
                };
                let call = self.ai_node(&token.node)?;
                let key = activation_key(state.owner.iter().map(|(_, id)| *id), token.id);
                if let Some(prior) = observations.get(&key)
                    && !matches!(phase,Phase::Failed(reason) if prior.reason==Some(*reason))
                {
                    return Err(INVALID.into());
                }
                if let Phase::Reserved(saved) = phase {
                    let bound = call.prepare(input, &token.values).map_err(|_| INVALID)?;
                    if uuid::Uuid::parse_str(&saved.operation).is_err()
                        || saved.fingerprint
                            != saved.fingerprint(
                                instance,
                                state,
                                token,
                                call.contract(),
                                digest(&(&bound.values, &bound.files))?,
                            )?
                    {
                        return Err(INVALID.into());
                    }
                }
            }
            for child in state.children.values() {
                let key = (
                    self.namespace.into(),
                    self.version.into(),
                    child.process.clone(),
                );
                let graph = definitions.get(&key).ok_or(INVALID)?;
                graph.validate_ai(
                    &child.input,
                    &child.checkpoint,
                    instance,
                    definitions,
                    observations,
                )?;
            }
            Ok(())
        }

        async fn selected_ai_files(
            &self,
            registry: &Registry,
            instance: &str,
            state: &LiveState<D>,
            bound: &Bound,
            binding: &crate::inference::worker::Binding,
        ) -> Result<Vec<crate::inference::worker::File>, Reason> {
            use crate::inference::{MAX_FILE_BYTES, MAX_FILES, Selection, worker::File};
            if bound.files.len() > binding.max_files.min(MAX_FILES) {
                return Err(Reason::RequestLimit);
            }
            let mut remaining = binding.max_file_bytes.min(MAX_FILE_BYTES);
            let mut files = Vec::new();
            for (port, selection) in &bound.files {
                let (media, bytes) = match selection {
                    Selection::Start(index) if state.owner.is_empty() => {
                        registry.selected(instance, None, *index, remaining).await?
                    }
                    Selection::Reply {
                        peer,
                        index,
                        activation,
                    } => {
                        if !state
                            .history
                            .get(activation)
                            .is_some_and(|(name, _)| name == peer)
                            || state
                                .history
                                .iter()
                                .any(|(id, (name, _))| id > activation && name == peer)
                            || !self.nodes.iter().any(|node| {
                                node.name == *peer
                                    && matches!(node.kind, GraphNodeKind::InputRequest { .. })
                            })
                        {
                            return Err(Reason::InvalidInput);
                        }
                        let request = state
                            .owner
                            .iter()
                            .map(|(_, id)| id.to_string())
                            .chain(std::iter::once(activation.to_string()))
                            .collect::<Vec<_>>()
                            .join("/");
                        registry
                            .selected(instance, Some(&request), *index, remaining)
                            .await?
                    }
                    Selection::Generated { peer, port, file } => {
                        if !state
                            .generated
                            .get(&file.activation)
                            .is_some_and(|files| files.contains(file))
                        {
                            return Err(Reason::InvalidInput);
                        }
                        if !state
                            .history
                            .get(&file.activation)
                            .is_some_and(|(name, _)| name == peer)
                            || state
                                .history
                                .iter()
                                .any(|(id, (name, _))| *id > file.activation && name == peer)
                            || !self
                                .ai_node(peer)
                                .is_ok_and(|call| call.contract().produces_files)
                        {
                            return Err(Reason::InvalidInput);
                        }
                        let scope = digest(&(instance, &state.identity, &state.owner, peer))
                            .map_err(|_| Reason::InvalidInput)?;
                        registry.generated(scope, port, file, remaining).await?
                    }
                    _ => return Err(Reason::InvalidInput),
                };
                remaining = remaining
                    .checked_sub(bytes.len())
                    .ok_or(Reason::RequestLimit)?;
                files.push(File { port, media, bytes });
            }
            Ok(files)
        }

        pub(crate) async fn reserve_ai(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            id: u64,
            instance: &str,
            registry: &Registry,
        ) -> Result<Option<Dispatch>, String> {
            let index = state.ready.iter().position(|t| t.id == id).ok_or(INVALID)?;
            let token = &state.ready[index];
            let call = self.ai_node(&token.node)?;
            match &token.role {
                Role::Ai(Phase::Failed(reason)) => {
                    return Err(format!("AI inference failed: {}", reason.code()));
                }
                Role::Ai(Phase::Reserved(_)) => {
                    // No new ticket for an existing reservation, even if the
                    // original worker crashed before it sent any bytes.
                    self.ai_failure(input, state, index, Reason::Interrupted, None)?;
                    return Ok(None);
                }
                Role::Ai(Phase::Ready) => {}
                _ => return Err(INVALID.into()),
            }
            let contract = call.contract();
            let adapter = registry.resolve(contract)?;
            let binding = adapter.binding();
            let bound = match call.prepare(input, &token.values) {
                Ok(bound) => bound,
                Err(_) => {
                    self.ai_failure(input, state, index, Reason::InvalidInput, None)?;
                    return Ok(None);
                }
            };
            let files = match self
                .selected_ai_files(registry, instance, state, &bound, &binding)
                .await
            {
                Ok(files) => files,
                Err(reason) => {
                    self.ai_failure(input, state, index, reason, None)?;
                    return Ok(None);
                }
            };
            let request = match Request::new(contract, call.node(), bound.values, files, &binding) {
                Ok(request) => request,
                Err(reason) => {
                    self.ai_failure(input, state, index, reason, None)?;
                    return Ok(None);
                }
            };
            let bound_id = digest(&(&request.values, &bound.files))?;
            let mut saved = Reservation {
                operation: uuid::Uuid::new_v4().to_string(),
                destination: match adapter.cloud_identity() {
                    Some(cloud) => digest(&(&binding, cloud))?,
                    None => digest(&binding)?,
                },
                request: digest(&(
                    bound_id,
                    request
                        .files
                        .iter()
                        .map(|file| {
                            (
                                file.port,
                                &file.media,
                                <[u8; 32]>::from(Sha256::digest(&file.bytes)),
                            )
                        })
                        .collect::<Vec<_>>(),
                ))?,
                fingerprint: [0; 32],
            };
            saved.fingerprint = saved.fingerprint(instance, state, token, contract, bound_id)?;
            let ticket = Ticket {
                operation: saved.operation.clone(),
                execution: state.execution.clone(),
                limit: binding.max_response,
                reply: Reply::error(Reason::Timeout, None),
            };
            state.inner.ready[index].role = Role::Ai(Phase::Reserved(Box::new(saved)));
            Ok(Some(Dispatch {
                #[cfg(feature = "mock-inference")]
                script: None,
                adapter,
                request,
                timeout: contract.timeout,
                ticket,
            }))
        }

        pub(crate) async fn accept_ai(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            id: u64,
            ticket: &Ticket,
            instance: &str,
            registry: &Registry,
        ) -> Result<(&'static str, Observation, Vec<FileRef>), String> {
            let index = state.ready.iter().position(|t| t.id == id).ok_or(INVALID)?;
            let token = &state.ready[index];
            let Role::Ai(Phase::Reserved(intent)) = &token.role else {
                return Err(INVALID.into());
            };
            if intent.operation != ticket.operation
                || !Arc::ptr_eq(&ticket.execution, &state.execution)
            {
                return Err(INVALID.into());
            }
            let call = self.ai_node(&token.node)?;
            let scope = digest(&(instance, &state.identity, &state.owner, call.node()))?;
            let mut written = Vec::new();
            let result = match ticket.reply.decode(call, ticket.limit) {
                Ok(answer) => match registry.persist(scope, id, answer.files()).await {
                    Ok(files) => {
                        written = files;
                        answer
                            .complete(written.clone())
                            .map_err(|_| Reason::Storage)
                    }
                    Err(reason) => Err(reason),
                },
                Err(reason) => Err(reason),
            };
            if result.is_err() {
                registry.discard(&written).await;
                written.clear();
            }
            let observation = Observation {
                reason: result.as_ref().err().copied(),
                status: ticket.reply.status,
                usage: ticket.reply.usage,
            };
            let published = if !written.is_empty()
                && state.inner.generated.insert(id, written.clone()).is_some()
            {
                Err(INVALID.into())
            } else {
                match result {
                    Ok(value) => self.complete_decoded_activation::<Task>(input, state, id, value),
                    Err(reason) => self.ai_failure(input, state, index, reason, observation.status),
                }
            };
            if let Err(error) = published {
                registry.discard(&written).await;
                return Err(error);
            }
            Ok((call.node(), observation, written))
        }

        fn ai_failure(
            &self,
            input: &D::Value,
            state: &mut LiveState<D>,
            index: usize,
            reason: Reason,
            status: Option<u16>,
        ) -> Result<(), String> {
            let name = &state.ready[index].node;
            let Some(link) = self.error_link(name, reason.route(), reason.code(), status)? else {
                state.inner.ready[index].role = Role::Ai(Phase::Failed(reason));
                return Ok(());
            };
            let call = self.ai_node(name)?;
            let value: D::Value = call.diagnostic(reason.code(), status).into();
            let mut token = state.inner.ready.remove(index);
            state
                .inner
                .history
                .insert(token.id, (token.node.clone(), value.clone()));
            D::put(&mut token.values, &token.node, value.clone())?;
            D::put(&mut state.inner.completed, &token.node, value)?;
            state.inner.close(token.id);
            self.enter(input, state, link, token.path, token.values, &mut 64)
        }
    }
}
