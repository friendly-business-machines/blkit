use super::*;
use std::{future::Future, pin::Pin};

type Attempt<'a> = Pin<Box<dyn Future<Output = Result<NamedOutcome, String>> + Send + 'a>>;

pub(crate) trait WorkerProcess {
    fn children(&self) -> Vec<&str>;
    fn services(&self) -> Vec<crate::outbound::Service>;
    fn contracts(&self) -> Vec<crate::inference::Contract>;
    fn install_inference(&mut self, registry: crate::inference::worker::Registry);
    fn check_configuration(&self) -> Result<(), String>;
    #[cfg(any(feature = "outbound-http", feature = "mock-http"))]
    fn install(&mut self, transport: crate::outbound::Transport);
    #[cfg(feature = "local-persistence")]
    fn validate_input(&self, input: &Value) -> Result<(), String>;
    #[cfg(feature = "local-persistence")]
    fn validate(
        &self,
        instance: &str,
        input: &Value,
        state: &GraphCheckpoint,
    ) -> Result<(), String>;
    #[cfg(feature = "local-persistence")]
    fn resume(&self, input: &Value, state: &mut GraphCheckpoint) -> Result<(), String>;
    #[cfg(any(test, feature = "local-persistence"))]
    fn input_pending(&self, input: &Value, state: &GraphCheckpoint) -> Result<bool, String>;
    fn respond(
        &self,
        input: &Value,
        state: &mut GraphCheckpoint,
        id: &str,
        response: Value,
    ) -> Result<(), String>;
    fn execute<'a>(
        &'a self,
        input: &'a Value,
        state: GraphCheckpoint,
        permits: &'a Arc<Semaphore>,
        context: &'a Context,
    ) -> Attempt<'a>;
}

impl<D: GraphData> WorkerProcess for Process<D> {
    fn services(&self) -> Vec<crate::outbound::Service> {
        self.graph
            .nodes
            .iter()
            .filter_map(|node| match &node.kind {
                GraphNodeKind::Http(call) => Some(call.service),
                _ => None,
            })
            .collect()
    }
    fn contracts(&self) -> Vec<crate::inference::Contract> {
        self.graph
            .nodes
            .iter()
            .filter_map(|node| match &node.kind {
                GraphNodeKind::Ai(call) => Some(*call.contract()),
                _ => None,
            })
            .collect()
    }
    fn install_inference(&mut self, registry: crate::inference::worker::Registry) {
        self.inference = registry;
    }
    fn check_configuration(&self) -> Result<(), String> {
        for contract in self.contracts() {
            self.inference.resolve(&contract)?;
        }
        if !self.services().is_empty()
            && matches!(self.transport, crate::outbound::Transport::Disabled)
        {
            return Err("HTTP requires a configured durable worker".into());
        }
        Ok(())
    }
    #[cfg(any(feature = "outbound-http", feature = "mock-http"))]
    fn install(&mut self, transport: crate::outbound::Transport) {
        self.transport = transport;
    }

    fn children(&self) -> Vec<&str> {
        self.graph.child_processes().collect()
    }

    #[cfg(feature = "local-persistence")]
    fn validate_input(&self, input: &Value) -> Result<(), String> {
        (self.graph.decode_input)(input.clone()).map(drop)
    }

    #[cfg(feature = "local-persistence")]
    fn validate(
        &self,
        instance: &str,
        input: &Value,
        state: &GraphCheckpoint,
    ) -> Result<(), String> {
        let live = self.restore(state)?;
        let input = (self.graph.decode_input)(input.clone())?;
        self.graph
            .validate_ai(&input, &live, instance, &self.definitions, &live.inference)?;
        self.graph
            .validate_http(&input, &live, instance, &self.transport, &self.definitions)
    }

    #[cfg(feature = "local-persistence")]
    fn resume(&self, input: &Value, state: &mut GraphCheckpoint) -> Result<(), String> {
        let input = (self.graph.decode_input)(input.clone())?;
        let mut live = self.restore(state)?;
        self.graph
            .resume_due(&input, &mut live, crate::store::now_ms())?;
        *state = live.snapshot()?;
        Ok(())
    }

    #[cfg(any(test, feature = "local-persistence"))]
    fn input_pending(&self, input: &Value, state: &GraphCheckpoint) -> Result<bool, String> {
        let input = (self.graph.decode_input)(input.clone())?;
        let live = self.restore(state)?;
        scheduler::input_pending(&self.graph, &input, &live, &self.definitions)
    }

    fn respond(
        &self,
        input: &Value,
        state: &mut GraphCheckpoint,
        id: &str,
        response: Value,
    ) -> Result<(), String> {
        let input = (self.graph.decode_input)(input.clone())?;
        let mut live = self.restore(state)?;
        complete_request_with_ended(
            &self.graph,
            &self.definitions,
            &input,
            &mut live,
            id,
            response,
        )?;
        *state = live.snapshot()?;
        Ok(())
    }

    fn execute<'a>(
        &'a self,
        input: &'a Value,
        state: GraphCheckpoint,
        permits: &'a Arc<Semaphore>,
        context: &'a Context,
    ) -> Attempt<'a> {
        Box::pin(async move {
            let input = (self.graph.decode_input)(input.clone())?;
            let live = self.restore(&state)?;
            self.graph.validate_ai(
                &input,
                &live,
                &context.id,
                &self.definitions,
                &live.inference,
            )?;
            self.graph.validate_http(
                &input,
                &live,
                &context.id,
                &self.transport,
                &self.definitions,
            )?;
            execute_named(
                &self.graph,
                &input,
                live,
                permits,
                context,
                &self.definitions,
                (&self.transport, &self.inference),
            )
            .await
        })
    }
}
