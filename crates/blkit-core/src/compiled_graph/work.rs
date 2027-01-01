//! A dispatch ticket never crosses a persistence boundary. Restoring the
//! same checkpoint starts a different execution, even at the same node.
use super::*;
use std::{marker::PhantomData, sync::Arc};

/// One nominal result type per generated producer, even for equal port types.
pub trait Producer<D: GraphData>: Into<D::Output<Task>> + Sized + 'static {
    const NODE: &'static str;

    fn bind(call: Evaluate<D, Self>) -> Evaluate<D, D::Output<Task>> {
        Arc::new(move |input, fields| call(input, fields).map(Into::into))
    }
}

struct Ticket<D: GraphData> {
    execution: Arc<()>,
    id: u64,
    node: &'static str,
    input: D::Value,
    path: Vec<u64>,
}

/// The only way to obtain a completion is to execute the bound operation.
pub struct Completion<D: GraphData, P> {
    ticket: Ticket<D>,
    value: D::Value,
    producer: PhantomData<fn(P) -> P>,
}

#[cfg(feature = "worker")]
impl<D: GraphData> Completion<D, ()> {
    pub(crate) fn retry_copy(&self) -> Self {
        Self {
            ticket: Ticket {
                execution: self.ticket.execution.clone(),
                id: self.ticket.id,
                node: self.ticket.node,
                input: self.ticket.input.clone(),
                path: self.ticket.path.clone(),
            },
            value: self.value.clone(),
            producer: PhantomData,
        }
    }
}

pub(crate) enum Call<D: GraphData> {
    Sync(Evaluate<D, D::Output<Task>>),
    Async(AsyncEvaluate<D>),
}

/// A single activation, bound to the inputs and operation at dispatch time.
pub struct Work<D: GraphData, P> {
    ticket: Ticket<D>,
    source: D::Value,
    fields: D::Fields,
    call: Call<D>,
    producer: PhantomData<fn(P) -> P>,
}

impl<D: GraphData, P> Work<D, P> {
    pub fn execute(self) -> Result<Completion<D, P>, String> {
        let Call::Sync(call) = self.call else {
            return Err("async task requires async executor".into());
        };
        Ok(Completion {
            value: call(&self.source, &self.fields)?.into(),
            ticket: self.ticket,
            producer: PhantomData,
        })
    }

    pub async fn execute_async(self) -> Result<Completion<D, P>, String> {
        match self.call {
            Call::Sync(_) => self.execute(),
            Call::Async(call) => Ok(Completion {
                value: call(self.source, self.fields).await?.into(),
                ticket: self.ticket,
                producer: PhantomData,
            }),
        }
    }

    #[cfg(feature = "worker")]
    pub(crate) fn asynchronous(&self) -> bool {
        matches!(self.call, Call::Async(_))
    }
}

impl<D: GraphData> GraphDefinition<D> {
    pub fn work<P: Producer<D>>(
        &self,
        input: &D::Value,
        state: &LiveState<D>,
        task: Runnable,
    ) -> Result<Work<D, P>, String> {
        if self.elapsed_loop(state, state.now()) {
            return Err("task-iteration-limit".into());
        }
        self.bind_work(input, state, task.id(), Vec::new(), Some(P::NODE))
    }

    /// Commit the result of work issued by this execution.
    ///
    /// # Errors
    /// A stale or foreign ticket is rejected before advancing the clock.
    /// A valid ticket can become stale if an eligible timer interrupts its work.
    pub fn commit<P: Producer<D>>(
        &self,
        state: &mut LiveState<D>,
        completion: Completion<D, P>,
    ) -> Result<(), String> {
        let now = crate::store::now_ms();
        if state.boundaries.is_some() && self.waiting_until(state).is_some_and(|at| at <= now) {
            self.validate_ticket(state, &[], &completion.ticket)?;
            self.resume_due(&completion.ticket.input, state, now)?;
        }
        self.accept(state, &[], completion)
    }

    /// Execute one synchronous task chosen from runnable.
    pub fn step(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        task: Runnable,
    ) -> Result<(), String> {
        self.step_with_clock(input, state, task, None)
    }

    /// Execute at a controlled instant, processing eligible timers first.
    ///
    /// # Errors
    /// Returns an error for a non-positive Unix millisecond timestamp, an
    /// invalid activation or a failed graph transition.
    pub fn step_at(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        task: Runnable,
        at_ms: i64,
    ) -> Result<(), String> {
        Self::validate_time(at_ms)?;
        self.step_with_clock(input, state, task, Some(at_ms))
    }

    fn step_with_clock(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        task: Runnable,
        clock: Option<i64>,
    ) -> Result<(), String> {
        let now = clock.unwrap_or_else(crate::store::now_ms);
        self.check_loop_bounds(state, now)?;
        let due = |state: &LiveState<D>, now| {
            state.boundaries.is_some() && self.waiting_until(state).is_some_and(|at| at <= now)
        };
        let active = |state: &LiveState<D>| state.ready.iter().any(|token| token.id == task.id());
        if due(state, now) && active(state) {
            self.resume_due(input, state, now)?;
            if !active(state) {
                return Ok(());
            }
        }
        let work = self.bind_work::<()>(input, state, task.id(), Vec::new(), None)?;
        let result = work.execute();
        let now = clock.unwrap_or_else(crate::store::now_ms);
        if due(state, now) {
            self.resume_due(input, state, now)?;
            if !active(state) {
                return Ok(());
            }
        }
        let result = result?;
        state.inner.clock = clock;
        let accepted = self.accept(state, &[], result);
        state.inner.clock = None;
        accepted
    }

    pub(crate) fn bind_work<P>(
        &self,
        input: &D::Value,
        state: &LiveState<D>,
        id: u64,
        path: Vec<u64>,
        expected: Option<&str>,
    ) -> Result<Work<D, P>, String> {
        self.check_identity(state)?;
        if state.outcome().is_some() || state.terminal().is_some() {
            return Err("graph already terminal".into());
        }
        let token = state
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("task activation not ready")?;
        let node = self
            .nodes
            .iter()
            .find(|node| node.name == token.node)
            .ok_or("unknown task node")?;
        if expected.is_some_and(|name| name != node.name) {
            return Err("activation belongs to another producer".into());
        }
        let call = match &node.kind {
            GraphNodeKind::Task(call)
            | GraphNodeKind::TaskWithCancel(call, _)
            | GraphNodeKind::TaskLoop(call, _)
            | GraphNodeKind::MultiInstance { task: call, .. } => Call::Sync(call.clone()),
            GraphNodeKind::AsyncTask(call)
            | GraphNodeKind::AsyncTaskLoop(call, _)
            | GraphNodeKind::AsyncMultiInstance { task: call, .. } => Call::Async(call.clone()),
            GraphNodeKind::Ai(_) => return Err("AI inference requires a durable worker".into()),
            GraphNodeKind::Http(_) => return Err("HTTP requires a durable worker".into()),
            _ => return Err("activation is not runnable work".into()),
        };
        Ok(Work {
            ticket: Ticket {
                execution: state.execution.clone(),
                id,
                node: node.name,
                input: input.clone(),
                path,
            },
            call,
            source: self.activation_input(state, id, input)?.clone(),
            fields: token.values.clone(),
            producer: PhantomData,
        })
    }

    fn validate_ticket(
        &self,
        state: &LiveState<D>,
        path: &[u64],
        ticket: &Ticket<D>,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        if !Arc::ptr_eq(&ticket.execution, &state.execution)
            || ticket.path != path
            || !state
                .ready
                .iter()
                .any(|token| token.id == ticket.id && token.node == ticket.node)
        {
            return Err("stale task completion".into());
        }
        Ok(())
    }

    pub(crate) fn accept<P>(
        &self,
        state: &mut LiveState<D>,
        path: &[u64],
        completion: Completion<D, P>,
    ) -> Result<(), String> {
        self.validate_ticket(state, path, &completion.ticket)?;
        let Ticket { id, input, .. } = completion.ticket;
        if self.elapsed_loop(state, state.now()) {
            state
                .inner
                .finish(Err(GraphTerminal::Error("task-iteration-limit".into())));
            return Err("task-iteration-limit".into());
        }
        self.complete_value(&input, state, id, completion.value)
    }
}
