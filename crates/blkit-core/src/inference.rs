//! Typed inference boundary shared by direct consumers and durable workers.
#[cfg(feature = "inference-worker")]
mod live;
#[cfg(feature = "worker")]
mod storage;
#[cfg(feature = "worker")]
pub mod worker;
use crate::compiled_graph::{GraphData, Producer, Task};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};

#[cfg(any(
    feature = "inference-worker",
    all(
        feature = "worker",
        any(feature = "attachment-local", feature = "attachment-cloud"),
        any(feature = "local-persistence", feature = "remote-persistence")
    )
))]
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(2 * bytes.len());
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub const MAX_FILES: usize = 8;
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_REQUEST: usize = 16 * 1024 * 1024;
pub const MAX_RESPONSE: usize = 2 * 1024 * 1024;
pub const MAX_DERIVED: usize = 2 * 1024 * 1024;
pub const MAX_TOKENS: u32 = 4096;

pub fn valid_media(media: &str, bytes: &[u8]) -> bool {
    match media {
        "text/plain" | "text/markdown" if std::str::from_utf8(bytes).is_ok() => true,
        "application/json" => std::str::from_utf8(bytes)
            .is_ok_and(|s| serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok()),
        "application/pdf" if bytes.starts_with(b"%PDF-") => true,
        "image/jpeg" if bytes.starts_with(&[255, 216, 255]) => true,
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => true,
        _ => false,
    }
}
#[derive(Clone, Copy, Serialize)]
pub struct Contract {
    pub service: &'static str,
    pub namespace: &'static str,
    pub version: &'static str,
    pub prompt: &'static str,
    pub schema: &'static str,
    pub timeout: Duration,
    pub reads_files: bool,
    pub produces_files: bool,
}

/// Storage keys and original filenames never enter the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRef {
    id: String,
    scope: [u8; 32],
    digest: [u8; 32],
    pub(crate) activation: u64,
    port: String,
    media: String,
    size: u64,
}

#[derive(Clone, Serialize)]
pub enum Selection {
    Start(u32),
    Reply {
        peer: &'static str,
        index: u32,
        activation: u64,
    },
    Generated {
        peer: &'static str,
        port: &'static str,
        file: FileRef,
    },
}

#[derive(Serialize)]
pub struct Bound {
    pub values: serde_json::Value,
    pub files: Vec<(&'static str, Selection)>,
}

pub struct Rendered {
    pub port: &'static str,
    pub media: &'static str,
    pub bytes: Vec<u8>,
}

type Finish<T> = Box<dyn FnOnce(Vec<FileRef>) -> Result<T, String> + Send>;

/// The producer can publish only after all declared files have been stored.
pub struct Answer<T> {
    files: Vec<Rendered>,
    finish: Finish<T>,
}
impl<T> Answer<T> {
    pub fn files(&self) -> &[Rendered] {
        &self.files
    }

    pub fn complete(self, files: Vec<FileRef>) -> Result<T, String> {
        if files.len() != self.files.len()
            || files.iter().zip(&self.files).any(|(file, expected)| {
                file.port != expected.port
                    || file.media != expected.media
                    || file.size != expected.bytes.len() as u64
            })
        {
            return Err("invalid generated file references".into());
        }
        (self.finish)(files)
    }
}

type Prepare<D> = fn(&<D as GraphData>::Value, &<D as GraphData>::Fields) -> Result<Bound, String>;
type Decode<T> = Arc<dyn Fn(&[u8]) -> Result<Answer<T>, String> + Send + Sync>;
type DiagnosticOutput<T> = Arc<dyn Fn(&'static str, Option<u16>) -> T + Send + Sync>;
type Diagnostic<T> = fn(&'static str, Option<u16>) -> T;

pub struct Inference<D: GraphData> {
    node: &'static str,
    contract: Contract,
    prepare: Prepare<D>,
    decode: Decode<D::Output<Task>>,
    diagnostic: DiagnosticOutput<D::Output<Task>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    result: T,
}

impl<D: GraphData> Inference<D> {
    pub fn bind<P, T>(
        contract: Contract,
        prepare: Prepare<D>,
        render: fn(&T) -> Result<Vec<Rendered>, String>,
        success: fn(T, Vec<FileRef>) -> Result<P, String>,
        diagnostic: Diagnostic<P>,
    ) -> Self
    where
        P: Producer<D>,
        T: Serialize + serde::de::DeserializeOwned + Send + 'static,
    {
        Self {
            node: P::NODE,
            contract,
            prepare,
            diagnostic: Arc::new(move |code, status| diagnostic(code, status).into()),
            decode: Arc::new(move |bytes| {
                if bytes.len() > MAX_RESPONSE {
                    return Err("response_limit".into());
                }
                let invalid = || "invalid_response".to_string();
                let answer: Envelope<T> = serde_json::from_slice(bytes).map_err(|_| invalid())?;
                let raw: serde_json::Value =
                    serde_json::from_slice(bytes).map_err(|_| invalid())?;
                if serde_json::to_value(&answer).map_err(|_| invalid())? != raw {
                    return Err(invalid());
                }
                let files = render(&answer.result)?;
                if files.len() > MAX_FILES
                    || files.iter().map(|f| f.bytes.len()).sum::<usize>() > MAX_DERIVED
                {
                    return Err("response_limit".into());
                }
                Ok(Answer {
                    files,
                    finish: Box::new(move |refs| success(answer.result, refs).map(Into::into)),
                })
            }),
        }
    }

    pub fn contract(&self) -> &Contract {
        &self.contract
    }
    pub fn node(&self) -> &'static str {
        self.node
    }
    pub fn prepare(&self, input: &D::Value, fields: &D::Fields) -> Result<Bound, String> {
        (self.prepare)(input, fields)
    }
    pub fn decode_response(&self, bytes: &[u8]) -> Result<Answer<D::Output<Task>>, String> {
        (self.decode)(bytes)
    }
    pub fn diagnostic(&self, code: &'static str, status: Option<u16>) -> D::Output<Task> {
        (self.diagnostic)(code, status)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    InvalidInput,
    UnsupportedMedia,
    RequestLimit,
    ResponseLimit,
    InvalidResponse,
    Truncated,
    Refused,
    RateLimited,
    Authentication,
    Rejected,
    Connection,
    Timeout,
    Interrupted,
    Storage,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for Reason {}
impl Reason {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::UnsupportedMedia => "unsupported_media",
            Self::RequestLimit => "request_limit",
            Self::ResponseLimit => "response_limit",
            Self::InvalidResponse => "invalid_response",
            Self::Truncated => "truncated",
            Self::Refused => "refused",
            Self::RateLimited => "rate_limited",
            Self::Authentication => "authentication",
            Self::Rejected => "rejected",
            Self::Connection => "connection",
            Self::Timeout => "timeout",
            Self::Interrupted => "interrupted",
            Self::Storage => "storage",
        }
    }
    pub fn route(self) -> &'static str {
        match self {
            Self::Refused => "ai_refusal",
            Self::Interrupted | Self::Timeout => "ai_uncertain",
            _ => "ai_failure",
        }
    }
}

/// The only inference metadata eligible for the worker's invocation log.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub reason: Option<Reason>,
    pub status: Option<u16>,
    pub usage: Usage,
}

impl Observation {
    #[cfg(feature = "logging")]
    pub fn committed(self, instance: &str, node: &str, activation: &str) {
        tracing::info!(instance,node,activation,reason=self.reason.map_or("success",Reason::code),
            status=?self.status,input_tokens=?self.usage.input,output_tokens=?self.usage.output,
            "AI inference committed");
    }
}
