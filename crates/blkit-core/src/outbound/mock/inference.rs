//! The durable cursor is advanced by the same checkpoint as the reservation.
//! Only the offline runner has a fixture ledger or a process identifier here.
use super::*;
use crate::inference::{
    Reason,
    worker::{Reply as AiReply, Request as AiRequest},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Answer {
    Respond(String),
    Failure,
    Refusal,
    Timeout,
    Uncertain,
}

pub(crate) struct Plan {
    mock: Arc<Mock>,
    index: usize,
    position: usize,
    instance: String,
}

impl Mock {
    pub(crate) fn plan(
        self: &Arc<Self>,
        request: &AiRequest,
        instance: &str,
        cursors: &mut BTreeMap<String, usize>,
    ) -> Result<Plan, String> {
        let mut selected = None;
        for (index, fixture) in self.fixtures.iter().enumerate() {
            let (namespace, version, peer) = &fixture.peer;
            if [namespace.as_str(), version.as_str(), peer.as_str()] != request.peer {
                continue;
            }
            if !fixture.when.iter().all(|(key, expected)| {
                if let Some(value) = request.values.get(key) {
                    return equal(expected, value);
                }
                request
                    .files
                    .iter()
                    .find(|f| f.port == key)
                    .is_some_and(|file| {
                        expected.as_str().is_some_and(|text| {
                            text.len() == file.bytes.len() * 2
                                && text
                                    .as_bytes()
                                    .as_chunks::<2>()
                                    .0
                                    .iter()
                                    .zip(&file.bytes)
                                    .all(|(hex, byte)| {
                                        std::str::from_utf8(hex)
                                            .ok()
                                            .and_then(|s| u8::from_str_radix(s, 16).ok())
                                            == Some(*byte)
                                    })
                        })
                    })
            }) {
                continue;
            }
            if selected.replace((index, fixture)).is_some() {
                return Err("ambiguous AI mock".into());
            }
        }
        let (index, fixture) = selected.ok_or("no matching AI mock fixture")?;
        let cursor = cursors.entry(fixture.location.clone()).or_default();
        let position = *cursor;
        if !matches!(
            fixture.events.get(position).map(|e| &e.result),
            Some(Outcome::Inference(_))
        ) {
            return Err(format!("{}: AI mock sequence exhausted", fixture.location));
        }
        *cursor += 1;
        Ok(Plan {
            mock: self.clone(),
            index,
            position,
            instance: instance.into(),
        })
    }
}
impl Plan {
    pub(crate) async fn send(self, operation: &str) -> AiReply {
        let fixture = &self.mock.fixtures[self.index];
        let event = &fixture.events[self.position];
        {
            let mut instances = self
                .mock
                .instances
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let ledger = instances.entry(self.instance.clone()).or_default();
            ledger.sent.push(Invocation {
                peer: fixture.peer.clone(),
                fixture: fixture.location.clone(),
                instance: self.instance,
                operation: operation.into(),
                ordinal: 1,
                inputs: Value::Null,
            });
        }
        if event.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(event.delay_ms)).await;
        }
        let Outcome::Inference(answer) = &event.result else {
            unreachable!("checked when planning")
        };
        match answer {
            Answer::Respond(raw) => AiReply::completed(raw.as_bytes().to_vec()),
            Answer::Failure => AiReply::error(Reason::Rejected, None),
            Answer::Refusal => AiReply::error(Reason::Refused, None),
            Answer::Timeout => AiReply::error(Reason::Timeout, None),
            Answer::Uncertain => AiReply::error(Reason::Interrupted, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[tokio::test]
    async fn committed_positions_survive_a_new_ledger() {
        let script=json!([{"location":"choice:2","peer":["support","1","choose"],"when":{"cost":12.34},
            "events":[{"delay_ms":0,"result":{"inference":"refusal"}},{"delay_ms":0,"result":{"inference":"timeout"}}]}]).to_string();
        let request = AiRequest {
            peer: ["support", "1", "choose"],
            prompt: "Classify",
            schema: "{}",
            values: json!({"cost":"12.340"}),
            files: vec![],
            max_tokens: 20,
        };
        let first = Arc::new(Mock::new(&script).unwrap());
        let mut positions = BTreeMap::new();
        let a = first.plan(&request, "id", &mut positions).unwrap();
        assert_eq!(a.send("op").await.reason, Some(Reason::Refused));
        let bytes = serde_json::to_vec(&positions).unwrap();
        let mut restored = serde_json::from_slice(&bytes).unwrap();
        let second = Arc::new(Mock::new(&script).unwrap());
        let b = second.plan(&request, "id", &mut restored).unwrap();
        assert_eq!(b.send("other").await.reason, Some(Reason::Timeout));
        assert!(second.plan(&request, "id", &mut restored).is_err());
        assert_eq!(second.counts("id", "support", "1")["choose"], 1);
    }
}
