pub(crate) mod outcome;
use std::time::Duration;

pub const BODY_LIMIT: usize = 1024 * 1024;
pub const URL_LIMIT: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service {
    pub name: &'static str,
    pub bearer: bool,
}

#[derive(Clone)]
pub struct Request {
    pub service: Service,
    pub path: &'static str,
    pub query: String,         // encoded, without leading question mark
    pub body: Option<Vec<u8>>, // Some for POST
    pub provider: bool,
    pub timeout: Duration,
    pub retry: Option<crate::RetryPolicy>,
    pub namespace: &'static str,
    pub version: &'static str,
    pub peer: &'static str,
    pub inputs: serde_json::Value, // mock-only, null for live
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Response { status: u16, body: Vec<u8> }, // caller handles non-2xx as HTTP status
    InvalidResponse(u16),                    // media type or encoding
    ResponseLimit(u16),
    Interrupted(Option<u16>), // potentially sent, incomplete
    Timeout(Option<u16>),
    Connection, // definitely before transmission
    Tls,
    RequestLimit,
    Configuration,
    Fixture(String), // sanitized fixture error
}

#[cfg(feature = "worker")]
pub struct Attempt {
    pub request: Request,
    pub instance: String,
    pub operation: String, // stable uuid used as provider key
    pub ordinal: u32,      // 1-based
}

use crate::compiled_graph::{GraphData, Producer, Task};
use std::sync::Arc;

type Prepare<D> =
    fn(&<D as GraphData>::Value, &<D as GraphData>::Fields, bool) -> Result<Request, String>;
pub(crate) type Decode<T> = Arc<dyn Fn(&[u8]) -> Result<T, String> + Send + Sync>;
#[cfg(feature = "worker")]
type Diagnostic<T> = Arc<dyn Fn(&'static str, Option<u16>) -> T + Send + Sync>;

/// Typed graph callbacks. No client or dispatch capability is exposed by a graph.
pub struct Http<D: GraphData> {
    pub(crate) node: &'static str,
    pub(crate) service: Service,
    pub(crate) prepare: Prepare<D>,
    pub(crate) decode: Decode<D::Output<Task>>,
    #[cfg(feature = "worker")]
    pub(crate) diagnostic: Diagnostic<D::Output<Task>>,
}

impl<D: GraphData> Http<D> {
    /// Encode the bound inputs without dispatching a request.
    ///
    /// # Errors
    /// Returns an error for missing inputs or a request over the wire limits.
    pub fn prepare(
        &self,
        source: &D::Value,
        fields: &D::Fields,
        mocked: bool,
    ) -> Result<Request, String> {
        let request = (self.prepare)(source, fields, mocked)?;
        if request.peer != self.node || request.service != self.service {
            return Err("HTTP producer or service mismatch".into());
        }
        Ok(request)
    }

    /// Decode a successful response without completing the activation.
    ///
    /// # Errors
    /// Rejects responses that do not match the declared result type.
    pub fn decode_response(&self, bytes: &[u8]) -> Result<D::Output<Task>, String> {
        (self.decode)(bytes)
    }

    pub fn bind<P: Producer<D>>(
        service: Service,
        prepare: Prepare<D>,
        decode: fn(&[u8]) -> Result<P, String>,
        diagnostic: fn(&'static str, Option<u16>) -> P,
    ) -> Self {
        #[cfg(not(feature = "worker"))]
        let _ = diagnostic;
        Self {
            node: P::NODE,
            service,
            prepare,
            decode: Arc::new(move |bytes| decode(bytes).map(Into::into)),
            #[cfg(feature = "worker")]
            diagnostic: Arc::new(move |reason, status| diagnostic(reason, status).into()),
        }
    }
}

/// Deserialize directly into the generated type so duplicate record keys are
/// rejected. Comparing the shape also excludes serde's positional struct form
/// and decimal conversions that would change the value on the wire.
pub fn decode<T: serde::de::DeserializeOwned + serde::Serialize>(
    bytes: &[u8],
) -> Result<T, String> {
    let invalid = || "invalid_response".to_owned();
    if bytes.len() > BODY_LIMIT {
        return Err("response_limit".into());
    }
    let typed: T = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if serde_json::to_value(&typed).map_err(|_| invalid())? != raw {
        return Err(invalid());
    }
    Ok(typed)
}

pub fn query(entries: &[(&str, &str)]) -> Result<String, String> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut out = String::new();
    for (index, (key, value)) in entries.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        for (part, text) in [key, value].into_iter().enumerate() {
            if part == 1 {
                out.push('=');
            }
            if out.len() > URL_LIMIT {
                return Err("request_limit".into());
            }
            for byte in text.bytes() {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    out.push(char::from(byte));
                } else {
                    out.push('%');
                    out.push(char::from(HEX[(byte >> 4) as usize]));
                    out.push(char::from(HEX[(byte & 15) as usize]));
                }
                if out.len() > URL_LIMIT {
                    return Err("request_limit".into());
                }
            }
        }
    }
    Ok(out)
}

/// Serialize heterogeneous typed fields directly into a bounded JSON object.
pub struct Body(Vec<u8>);
impl std::io::Write for Body {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > BODY_LIMIT - self.0.len() {
            return Err(std::io::Error::other("request_limit"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Default for Body {
    fn default() -> Self {
        Self(vec![b'{'])
    }
}
impl Body {
    /// Append a JSON object member.
    ///
    /// # Errors
    /// Serialization or size errors leave the previously written fields intact.
    pub fn field(&mut self, key: &str, value: &impl serde::Serialize) -> Result<(), String> {
        let start = self.0.len();
        self.append(key, value)
            .inspect_err(|_| self.0.truncate(start))
    }
    fn append(&mut self, key: &str, value: &impl serde::Serialize) -> Result<(), String> {
        use std::io::Write;
        let limit = || "request_limit".to_owned();
        if self.0.len() > 1 {
            self.write_all(b",").map_err(|_| limit())?;
        }
        serde_json::to_writer(&mut *self, key).map_err(|_| limit())?;
        self.write_all(b":").map_err(|_| limit())?;
        serde_json::to_writer(self, value).map_err(|_| limit())
    }
    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        use std::io::Write;
        self.write_all(b"}").map_err(|_| "request_limit")?;
        Ok(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_field_leaves_the_previous_object_intact() {
        let mut body = Body::default();
        body.field("a", &true).unwrap();
        assert!(body.field("bad", &"x".repeat(BODY_LIMIT)).is_err());
        body.field("b", &false).unwrap();
        assert_eq!(body.finish().unwrap(), br#"{"a":true,"b":false}"#);
    }

    #[test]
    fn wire_limits_are_on_encoded_bytes() {
        assert_eq!(
            query(&[("postal code", "08 &=☃"), ("flag", "true")]).unwrap(),
            "postal%20code=08%20%26%3D%E2%98%83&flag=true"
        );
        assert!(query(&[("key", &" ".repeat(URL_LIMIT / 3))]).is_err());
        let mut body = Body::default();
        body.field("a", &"0".repeat(BODY_LIMIT - 8)).unwrap();
        assert_eq!(body.finish().unwrap().len(), BODY_LIMIT);
        assert!(
            Body::default()
                .field("a", &"\\n".repeat(BODY_LIMIT))
                .is_err()
        );
    }
}

#[cfg(feature = "outbound-http")]
pub mod live;
#[cfg(feature = "mock-http")]
pub mod mock;

#[cfg(feature = "worker")]
#[derive(Clone)]
pub(crate) enum Transport {
    Disabled,
    #[cfg(feature = "outbound-http")]
    Live(Arc<live::Live>),
    #[cfg(feature = "mock-http")]
    Mock(Arc<mock::Mock>),
}

/// Resolve service configuration once, before constructing or advertising a worker.
#[cfg(feature = "outbound-http")]
pub fn with_live(
    definitions: impl crate::compiled_graph::IntoExecutables,
    env_file: Option<&std::path::Path>,
) -> Result<Vec<crate::compiled_graph::Executable>, String> {
    install_live(definitions, |services| live::Live::load(services, env_file))
}

/// Use the remote worker's existing snapshot for all provider settings.
///
/// # Errors
/// Rejects missing or invalid settings before the worker advertises itself.
#[cfg(all(feature = "outbound-http", feature = "remote-persistence"))]
pub fn with_remote_config(
    definitions: impl crate::compiled_graph::IntoExecutables,
    config: &crate::postgres_config::EffectivePostgresConfig,
) -> Result<Vec<crate::compiled_graph::Executable>, String> {
    install_live(definitions, |services| {
        live::Live::from_environment(services, &config.values)
    })
}

#[cfg(feature = "outbound-http")]
fn install_live(
    definitions: impl crate::compiled_graph::IntoExecutables,
    configure: impl FnOnce(&[Service]) -> Result<live::Live, String>,
) -> Result<Vec<crate::compiled_graph::Executable>, String> {
    let mut graphs = definitions.executables();
    let services: Vec<_> = graphs
        .iter()
        .flat_map(|graph| graph.scope.services())
        .collect();
    if !services.is_empty() {
        let live = Arc::new(configure(&services)?);
        for graph in &mut graphs {
            graph.scope.install(Transport::Live(live.clone()));
        }
    }
    Ok(graphs)
}

/// Construct a wholly offline worker. No service configuration is read.
#[cfg(feature = "mock-http")]
pub fn with_mock(
    definitions: impl crate::compiled_graph::IntoExecutables,
    mock: Arc<mock::Mock>,
) -> Vec<crate::compiled_graph::Executable> {
    let mut graphs = definitions.executables();
    for graph in &mut graphs {
        graph.scope.install(Transport::Mock(mock.clone()));
    }
    graphs
}
