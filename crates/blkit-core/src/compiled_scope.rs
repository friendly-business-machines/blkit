//! A registry entry erases only the scope's Rust type. All operations within
//! that scope, including child calls, share its concrete graph data.
use crate::compiled_graph::{GraphCheckpoint, GraphData, GraphDefinition, LiveState};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) type Key = (String, String, String);
pub(crate) type Definitions<D> = HashMap<Key, Arc<GraphDefinition<D>>>;

pub struct Executable {
    pub(crate) namespace: &'static str,
    pub(crate) version: &'static str,
    pub(crate) name: &'static str,
    #[cfg(feature = "worker")]
    pub(crate) retry: Option<crate::RetryPolicy>,
    #[cfg(feature = "worker")]
    pub(crate) deadline: Option<crate::DeadlinePolicy>,
    #[cfg(feature = "worker")]
    pub(crate) group: Arc<()>,
    pub(crate) scope: Box<dyn Execution>,
}

pub(crate) struct Process<D: GraphData> {
    #[cfg(feature = "worker")]
    pub transport: crate::outbound::Transport,
    #[cfg(feature = "worker")]
    pub inference: crate::inference::worker::Registry,
    pub graph: Arc<GraphDefinition<D>>,
    pub definitions: Arc<Definitions<D>>,
}

pub trait IntoExecutables {
    fn executables(self) -> Vec<Executable>;
}

impl IntoExecutables for Vec<Executable> {
    fn executables(self) -> Vec<Executable> {
        self
    }
}

impl<D: GraphData> IntoExecutables for Vec<GraphDefinition<D>> {
    fn executables(self) -> Vec<Executable> {
        let graphs: Vec<_> = self.into_iter().map(Arc::new).collect();
        #[cfg(feature = "worker")]
        let group = Arc::new(());
        let definitions = Arc::new(
            graphs
                .iter()
                .map(|graph| {
                    (
                        (
                            graph.namespace.into(),
                            graph.version.into(),
                            graph.name.into(),
                        ),
                        graph.clone(),
                    )
                })
                .collect::<Definitions<D>>(),
        );
        graphs
            .into_iter()
            .map(|graph| Executable {
                namespace: graph.namespace,
                version: graph.version,
                name: graph.name,
                #[cfg(feature = "worker")]
                retry: graph.retry.clone(),
                #[cfg(feature = "worker")]
                deadline: graph.deadline.clone(),
                #[cfg(feature = "worker")]
                group: group.clone(),
                scope: Box::new(Process {
                    #[cfg(feature = "worker")]
                    transport: crate::outbound::Transport::Disabled,
                    #[cfg(feature = "worker")]
                    inference: Default::default(),
                    graph,
                    definitions: definitions.clone(),
                }),
            })
            .collect()
    }
}

impl<D: GraphData> Process<D> {
    pub(crate) fn restore(&self, checkpoint: &GraphCheckpoint) -> Result<LiveState<D>, String> {
        self.graph.restore_in(checkpoint, &self.definitions)
    }
}

impl Executable {
    pub fn namespace(&self) -> &str {
        self.namespace
    }
    pub fn version(&self) -> &str {
        self.version
    }
    pub fn name(&self) -> &str {
        self.name
    }

    pub fn checkpoint(&self, input: &Value) -> Result<GraphCheckpoint, String> {
        self.scope.start(input, false)
    }
    pub fn run(&self, input: &Value, checkpoint: &mut GraphCheckpoint) -> Result<Value, String> {
        self.scope.run(input, checkpoint)
    }
}

#[cfg(feature = "worker")]
pub(crate) use crate::runtime::WorkerProcess;
#[cfg(not(feature = "worker"))]
pub(crate) trait WorkerProcess {}
#[cfg(not(feature = "worker"))]
impl<D: GraphData> WorkerProcess for Process<D> {}

pub(crate) trait Execution: WorkerProcess + Send + Sync {
    fn start(&self, input: &Value, resume_due: bool) -> Result<GraphCheckpoint, String>;
    fn run(&self, input: &Value, checkpoint: &mut GraphCheckpoint) -> Result<Value, String>;
}

impl<D: GraphData> Execution for Process<D> {
    fn start(&self, input: &Value, resume_due: bool) -> Result<GraphCheckpoint, String> {
        let input = (self.graph.decode_input)(input.clone())
            .map_err(|err| format!("invalid input: {err}"))?;
        let mut state = self.graph.begin(&input)?;
        if resume_due {
            self.graph
                .resume_due(&input, &mut state, crate::store::now_ms())?;
        }
        state.snapshot()
    }
    fn run(&self, input: &Value, checkpoint: &mut GraphCheckpoint) -> Result<Value, String> {
        let mut state: LiveState<D> = self.restore(checkpoint)?;
        let result = self.graph.run(input, &mut state);
        *checkpoint = state.snapshot()?;
        result
    }
}
