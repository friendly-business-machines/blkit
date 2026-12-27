//! Offline transport for development runs. Dispatch only consumes a scripted
//! event. The worker still owns deadlines, decoding, classification and retries.
use super::{Attempt, BODY_LIMIT, Reply, Request};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

#[cfg(feature = "mock-inference")]
pub(crate) mod inference;
type Peer = (String, String, String);

#[derive(Deserialize)]
struct Fixture {
    peer: Peer,
    location: String,
    when: Map<String, Value>,
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    delay_ms: u64,
    result: Outcome,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    #[cfg(feature = "mock-inference")]
    Inference(inference::Answer),
    Respond {
        status: u16,
        body: String,
    },
    Timeout,
    ConnectionFailure,
}

/// One actual dispatch, including sends interrupted by a deadline.
#[derive(Clone)]
pub struct Invocation {
    pub peer: Peer,
    pub instance: String,
    pub fixture: String,
    pub operation: String,
    pub ordinal: u32,
    pub inputs: Value,
}

#[derive(Default)]
struct Sequence {
    next: usize,
    // The guard is dropped even if the worker cancels an in-flight delay.
    active: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct Instance {
    sequences: HashMap<usize, Sequence>,
    attempts: HashSet<(String, u32)>,
    sent: Vec<Invocation>,
    failure: Option<String>,
}

/// A single run's isolated mock scripts and invocation history.
pub struct Mock {
    fixtures: Vec<Fixture>,
    instances: Mutex<HashMap<String, Instance>>,
}

impl Mock {
    /// Load the checked script emitted by the fixture compiler.
    pub fn new(config: &str) -> Result<Self, String> {
        let fixtures = serde_json::from_str(config)
            .map_err(|_| "invalid mock fixture configuration".to_owned())?;
        Ok(Self {
            fixtures,
            instances: Mutex::default(),
        })
    }

    pub fn invocations(&self, instance: &str) -> Vec<Invocation> {
        self.instances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(instance)
            .map(|ledger| ledger.sent.clone())
            .unwrap_or_default()
    }

    /// Count actual sends across all activations without copying payloads.
    pub fn counts(&self, instance: &str, namespace: &str, version: &str) -> BTreeMap<String, u64> {
        let mut counts = BTreeMap::new();
        let instances = self
            .instances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ledger) = instances.get(instance) {
            for call in &ledger.sent {
                let (scope, rev, name) = &call.peer;
                if scope == namespace && rev == version {
                    *counts.entry(name.clone()).or_default() += 1;
                }
            }
        }
        counts
    }

    /// Fixture errors are independent of application status, including failure.
    pub fn failure(&self, instance: &str) -> Option<String> {
        self.instances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(instance)?
            .failure
            .clone()
    }

    pub(crate) fn record_failure(&self, instance: String, message: String) -> String {
        self.instances
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(instance)
            .or_default()
            .failure
            .get_or_insert_with(|| message.clone());
        message
    }

    fn select(&self, request: &Request) -> Result<(usize, &Fixture), String> {
        let mut candidate = None;
        let mut source = None;
        for (index, fixture) in self.fixtures.iter().enumerate() {
            let (namespace, version, peer) = &fixture.peer;
            if namespace != request.namespace || version != request.version || peer != request.peer
            {
                continue;
            }
            source = Some(&fixture.location);
            if fixture.when.iter().all(|(name, expected)| {
                request
                    .inputs
                    .get(name)
                    .is_some_and(|input| equal(expected, input))
            }) && let Some((_, previous)) = candidate.replace((index, fixture))
            {
                return Err(format!(
                    "ambiguous mock fixtures at {} and {}",
                    previous.location, fixture.location
                ));
            }
        }
        candidate.ok_or_else(|| match source {
            Some(file) => format!("no matching mock fixture (checked {file})"),
            None => "no mock fixture declared".into(),
        })
    }

    pub(crate) fn sequence(&self, request: &Request) -> Option<(usize, &str)> {
        self.select(request)
            .ok()
            .map(|(index, fixture)| (index, fixture.location.as_str()))
    }

    fn begin(
        &self,
        attempt: Attempt,
    ) -> Result<(&Event, tokio::sync::OwnedMutexGuard<()>), String> {
        let (index, fixture) = self.select(&attempt.request)?;
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| "mock ledger unavailable")?;
        let ledger = instances.entry(attempt.instance.clone()).or_default();
        let sequence = ledger.sequences.entry(index).or_default();
        let error = |message: &str| format!("{}: {message}", fixture.location);
        let guard = sequence
            .active
            .clone()
            .try_lock_owned()
            .map_err(|_| error("concurrent calls to a shared mock sequence"))?;
        let event = fixture
            .events
            .get(sequence.next)
            .ok_or_else(|| error("mock sequence exhausted"))?;
        if !ledger
            .attempts
            .insert((attempt.operation.clone(), attempt.ordinal))
        {
            return Err(error("duplicate mock attempt"));
        }
        sequence.next += 1;
        ledger.sent.push(Invocation {
            peer: fixture.peer.clone(),
            fixture: fixture.location.clone(),
            instance: attempt.instance,
            operation: attempt.operation,
            ordinal: attempt.ordinal,
            inputs: attempt.request.inputs,
        });
        Ok((event, guard))
    }

    pub(crate) async fn send(&self, attempt: Attempt) -> Reply {
        let instance = attempt.instance.clone();
        let peer = attempt.request.peer;
        let (event, _active) = match self.begin(attempt) {
            Ok(pair) => pair,
            Err(message) => {
                return Reply::Fixture(
                    self.record_failure(instance, format!("mock {peer}: {message}")),
                );
            }
        };
        if event.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(event.delay_ms)).await;
        } else {
            // Even an immediate scripted reply can race a sibling dispatch.
            tokio::task::yield_now().await;
        }
        match &event.result {
            #[cfg(feature = "mock-inference")]
            Outcome::Inference(_) => Reply::Fixture(
                self.record_failure(instance, "AI fixture used by an HTTP request".into()),
            ),
            Outcome::Timeout => Reply::Timeout(None),
            Outcome::ConnectionFailure => Reply::Connection,
            Outcome::Respond { status, .. } if !(200..300).contains(status) => Reply::Response {
                status: *status,
                body: Vec::new(),
            },
            Outcome::Respond { status, body } if body.len() > BODY_LIMIT => {
                Reply::ResponseLimit(*status)
            }
            Outcome::Respond { status, body } => Reply::Response {
                status: *status,
                body: body.as_bytes().to_owned(),
            },
        }
    }
}

// Match the typed BLKit input before its HTTP wire mapping. Decimal inputs
// use Serde strings, whereas a checked Number matcher is a numeric literal.
fn equal(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Number(n), Value::String(text)) => {
            let digits = n.to_string();
            let literal = if digits.contains(['e', 'E']) {
                Decimal::from_scientific(&digits)
            } else {
                Decimal::from_str_exact(&digits)
            };
            matches!((literal, Decimal::from_str_exact(text)), (Ok(a),Ok(b)) if a == b)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(l, r)| equal(l, r))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| equal(v, w)))
        }
        (Value::Number(_), _) => false,
        _ => expected == actual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbound::{Request, Service};
    use serde_json::json;
    use std::time::Duration;

    fn attempt(instance: &str, ordinal: u32) -> Attempt {
        Attempt {
            instance: instance.into(),
            operation: "operation".into(),
            ordinal,
            request: Request {
                namespace: "shipping",
                version: "1",
                peer: "quote",
                inputs: json!({"postcode":"0800","weight":"4.200","items":[{"value":"1.10","optional":null}]}),
                service: Service {
                    name: "carrier",
                    bearer: true,
                },
                path: "/quotes",
                query: String::new(),
                body: Some(vec![]),
                timeout: Duration::from_secs(1),
                retry: None,
                provider: true,
            },
        }
    }

    fn respond(status: u16, body: &str) -> Value {
        json!({"delay_ms":0, "result":{"respond":{"status":status, "body":body}}})
    }

    fn fixture(when: Value, events: Vec<Value>) -> Value {
        json!({"location":"carrier.mock.bl:4","peer":["shipping","1","quote"], "when":when, "events":events})
    }

    #[tokio::test]
    async fn ordered_attempts_match_decimals_and_isolate_instances() {
        let mock = Mock::new(
            &json!([fixture(
                json!({"weight":4.2,"items":[{"value":1.1,"optional":null}]}),
                vec![
                    respond(503, "{}"),
                    respond(503, "{}"),
                    respond(200, r#"{"amount":"16.00"}"#)
                ]
            )])
            .to_string(),
        )
        .unwrap();
        for (instance, ordinal, status) in
            [("a", 1, 503), ("a", 2, 503), ("b", 1, 503), ("a", 3, 200)]
        {
            let body = if status == 200 {
                r#"{"amount":"16.00"}"#
            } else {
                ""
            };
            assert_eq!(
                mock.send(attempt(instance, ordinal)).await,
                Reply::Response {
                    status,
                    body: body.as_bytes().into()
                }
            );
        }
        assert!(
            matches!(mock.send(attempt("a",4)).await, Reply::Fixture(error) if error.contains("exhausted"))
        );
        let sent = mock.invocations("a");
        assert_eq!(
            sent.iter().map(|i| i.ordinal).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(sent[0].inputs["weight"], "4.200");
        assert_eq!(sent[0].fixture, "carrier.mock.bl:4");
        assert_eq!(mock.invocations("b").len(), 1);
    }

    #[tokio::test]
    async fn reject_ambiguous_missing_and_duplicate_attempts_without_exposing_inputs() {
        let first = fixture(
            json!({"postcode":"0800"}),
            vec![respond(422, "{}"), respond(200, "false")],
        );
        let second = fixture(json!({"weight":4.2}), vec![respond(200, "{}")]);
        let mock = Mock::new(&json!([first, second]).to_string()).unwrap();
        let mut wrong = attempt("other", 1);
        wrong.request.version = "2";
        for input in [attempt("a", 1), wrong] {
            let Reply::Fixture(message) = mock.send(input).await else {
                panic!()
            };
            assert!(message.contains("quote") && !message.contains("0800"));
        }
        assert!(mock.failure("a").unwrap().contains("ambiguous"));
        assert!(mock.failure("other").unwrap().contains("no mock"));
        assert!(mock.failure("clean").is_none());
        let mock = Mock::new(&json!([first]).to_string()).unwrap();
        assert!(matches!(
            mock.send(attempt("a", 1)).await,
            Reply::Response { status: 422, .. }
        ));
        assert!(matches!(
            mock.send(attempt("a", 1)).await,
            Reply::Fixture(error) if error.contains("duplicate")
        ));
        assert_eq!(mock.invocations("a").len(), 1);
    }

    #[tokio::test]
    async fn exact_match_preserves_raw_bytes_and_checks_success_limits() {
        let mock = Mock::new(
            &json!([fixture(
                json!({"postcode":"0800","weight":4.2,"items":[{"value":1.1,"optional":null}]}),
                vec![
                    respond(200, "bad json"),
                    respond(201, &"x".repeat(BODY_LIMIT + 1))
                ]
            )])
            .to_string(),
        )
        .unwrap();
        for (field, value) in [
            ("postcode", json!("800")),
            ("weight", json!("4.200000000000000000000000001")),
            ("items", json!([{"value":"1.10"}])),
            ("items", json!([])),
        ] {
            let mut wrong = attempt("a", 1);
            wrong.request.inputs[field] = value;
            assert!(
                matches!(mock.send(wrong).await, Reply::Fixture(error) if error.contains("no matching"))
            );
        }
        assert_eq!(
            mock.send(attempt("a", 1)).await,
            Reply::Response {
                status: 200,
                body: b"bad json".to_vec()
            }
        );
        assert_eq!(mock.send(attempt("a", 2)).await, Reply::ResponseLimit(201));
        assert_eq!(mock.invocations("a").len(), 2);
    }

    #[tokio::test]
    async fn delay_consumes_on_dispatch_and_rejects_overlapping_calls() {
        let mock = Mock::new(
            &json!([fixture(
                json!({"postcode":"0800"}),
                vec![
                    json!({"delay_ms":60000,"result":"timeout"}),
                    json!({"delay_ms":0,"result":"connection_failure"}),
                    json!({"delay_ms":0,"result":"timeout"}),
                ]
            )])
            .to_string(),
        )
        .unwrap();
        {
            let delayed = mock.send(attempt("a", 1));
            tokio::pin!(delayed);
            assert!(futures_util::poll!(&mut delayed).is_pending());
            let mut other = attempt("a", 1);
            other.operation = "other".into();
            assert!(
                matches!(mock.send(other).await, Reply::Fixture(error) if error.contains("concurrent"))
            );
        }
        assert_eq!(mock.send(attempt("a", 2)).await, Reply::Connection);
        assert_eq!(mock.send(attempt("a", 3)).await, Reply::Timeout(None));
        assert_eq!(mock.invocations("a").len(), 3);
    }
}
