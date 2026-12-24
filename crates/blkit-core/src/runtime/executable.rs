use super::*;
use std::{future::Future, pin::Pin};

type Attempt<'a> = Pin<Box<dyn Future<Output = Result<NamedOutcome, String>> + Send + 'a>>;

pub(crate) trait WorkerProcess {
    fn children(&self) -> Vec<&str>;
    #[cfg(feature = "local-persistence")]
    fn validate_input(&self, input: &Value) -> Result<(), String>;
    #[cfg(feature = "local-persistence")]
    fn validate(&self, state: &GraphCheckpoint) -> Result<(), String>;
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
    fn children(&self) -> Vec<&str> {
        self.graph.child_processes().collect()
    }

    #[cfg(feature = "local-persistence")]
    fn validate_input(&self, input: &Value) -> Result<(), String> {
        (self.graph.decode_input)(input.clone()).map(drop)
    }

    #[cfg(feature = "local-persistence")]
    fn validate(&self, state: &GraphCheckpoint) -> Result<(), String> {
        self.restore(state).map(drop)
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
            execute_named(
                &self.graph,
                &input,
                live,
                permits,
                context,
                &self.definitions,
            )
            .await
        })
    }
}
