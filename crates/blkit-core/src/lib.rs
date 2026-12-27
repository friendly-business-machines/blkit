use std::time::Duration;

// Compile the CLI's canonical preparation helper in core's unit tests too.
#[cfg(test)]
extern crate self as blkit_core;
#[cfg(all(test, feature = "worker"))]
#[path = "../../../tools/test-support/graph.rs"]
mod fixture;
#[cfg(all(test, feature = "remote-persistence"))]
#[path = "../../blkit-cli/tests/support/postgres.rs"]
mod postgres_preparation;

#[cfg(all(
    any(feature = "attachment-local", feature = "attachment-cloud"),
    any(feature = "local-persistence", feature = "remote-persistence")
))]
pub mod attachment_reader;
#[cfg(any(feature = "attachment-local", feature = "attachment-cloud"))]
pub mod attachment_store;
pub mod compiled_graph;
mod compiled_scope;
pub mod dictionary;
#[cfg(feature = "remote-persistence")]
pub mod distributed;
#[cfg(any(
    feature = "remote-persistence",
    feature = "outbound-http",
    feature = "inference-worker"
))]
mod environment;
pub mod evaluation;
pub mod inference;
pub mod list_ops;
#[cfg(feature = "logging")]
pub mod logging;
#[cfg(all(
    feature = "api-server",
    any(feature = "attachment-local", feature = "attachment-cloud")
))]
pub mod multipart;
pub mod number_ops;
pub mod outbound;
#[cfg(feature = "remote-persistence")]
pub mod postgres_config;
#[cfg(feature = "remote-persistence")]
pub mod postgres_connection;
#[cfg(feature = "remote-persistence")]
pub mod postgres_schema;
#[cfg(feature = "remote-persistence")]
pub mod postgres_store;
#[cfg(feature = "remote-persistence")]
pub mod remote_executable;
#[cfg(feature = "worker")]
pub mod runtime;
#[cfg(all(
    feature = "api-server",
    any(
        feature = "remote-persistence",
        all(feature = "worker", feature = "local-persistence")
    )
))]
pub mod server;
mod store;
#[cfg(any(feature = "inference-worker", feature = "outbound-http"))]
mod transport;
pub use store::Attachment;
pub mod string_ops;
pub mod table;
pub mod temporal;
pub use table::{Cell, CellType, Table, TableRow, TypedTable};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub retry_for: Duration,
    pub retry_delay: Duration,
    pub backoff: &'static str,
}

#[derive(Clone, Debug)]
pub struct DeadlinePolicy {
    pub origin: &'static str,
    pub duration: Duration,
}
