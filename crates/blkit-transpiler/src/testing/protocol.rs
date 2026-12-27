// This private file is also compiled verbatim into the disposable runner.
// JSON is only used at the process boundary.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub struct Upload {
    pub media: String,
    pub content: Vec<u8>,
}
#[derive(Serialize, Deserialize)]
pub struct Script {
    pub files: Vec<Upload>,
    pub namespace: String,
    pub version: String,
    pub process: String,
    pub input: Value,
    pub replies: Vec<Reply>,
    pub fixtures: String,
}

#[derive(Serialize, Deserialize)]
pub struct Reply {
    pub files: Vec<Upload>,
    pub peer: String,
    pub value: Value,
}

#[derive(Serialize, Deserialize, PartialEq)]
pub struct Progress {
    pub step: usize,
    pub status: String,
}

#[derive(Serialize, Deserialize)]
pub enum Observation {
    Finished {
        result: Value,
        terminal: Option<String>,
        calls: BTreeMap<String, u64>,
    },
    MockFailure(String),
    Ambiguous,
    Rejected,
}

#[derive(Serialize, Deserialize)]
pub struct Report {
    pub progress: Progress,
    pub observation: Observation,
}
