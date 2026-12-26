#[cfg(any(test, feature = "worker"))]
use super::Reply;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    Configuration,
    RequestLimit,
    Connection,
    Tls,
    Timeout,
    HttpStatus,
    ResponseLimit,
    InvalidResponse,
}

#[cfg(any(test, feature = "worker"))]
impl Reason {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::RequestLimit => "request_limit",
            Self::Connection => "connection",
            Self::Tls => "tls",
            Self::Timeout => "timeout",
            Self::HttpStatus => "http_status",
            Self::ResponseLimit => "response_limit",
            Self::InvalidResponse => "invalid_response",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Failure {
    pub reason: Reason,
    pub status: Option<u16>,
    pub uncertain: bool,
    pub retryable: bool,
}

#[cfg(any(test, feature = "worker"))]
impl Failure {
    pub(crate) fn route(self) -> &'static str {
        if self.uncertain {
            "uncertain"
        } else {
            "http_failure"
        }
    }
    pub(crate) fn message(self) -> String {
        let status = self.status.map_or_else(|| "null".into(), |s| s.to_string());
        format!(
            "{} reason={} status={status}",
            self.route(),
            self.reason.code()
        )
    }
}

/// Configuration and matching errors in an offline test are outside
/// both the business outcome and the task retry policy.
#[cfg(any(test, feature = "worker"))]
#[derive(Debug)]
pub(crate) struct FixtureFailure(pub(crate) String);

/// The transport reports observations. Only the worker knows whether a POST
/// was attempted previously and whether the decoded result is usable.
#[cfg(any(test, feature = "worker"))]
pub(crate) fn classify<T>(
    reply: Reply,
    post: bool,
    unresolved: bool,
    decode: impl FnOnce(&[u8]) -> Result<T, String>,
) -> Result<Result<T, Failure>, FixtureFailure> {
    use Reason::*;
    let (reason, status, possible, retryable) = match reply {
        Reply::Response { status, body } if (200..300).contains(&status) => {
            if let Ok(value) = decode(&body) {
                return Ok(Ok(value));
            }
            (InvalidResponse, Some(status), true, false)
        }
        Reply::Response { status, .. } => (
            HttpStatus,
            Some(status),
            status == 408 || status >= 500,
            matches!(status, 408 | 429 | 500 | 502 | 503 | 504),
        ),
        Reply::InvalidResponse(s) => (InvalidResponse, Some(s), true, false),
        Reply::ResponseLimit(s) => (ResponseLimit, Some(s), true, false),
        Reply::Connection => (Connection, None, false, true),
        Reply::Interrupted(status) => (Connection, status, true, true),
        Reply::Timeout(status) => (Timeout, status, true, true),
        Reply::Tls => (Tls, None, false, false),
        Reply::RequestLimit => (RequestLimit, None, false, false),
        Reply::Configuration => (Configuration, None, false, false),
        Reply::Fixture(message) => return Err(FixtureFailure(message)),
    };
    Ok(Err(Failure {
        reason,
        status,
        uncertain: post && (unresolved || possible),
        retryable,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classify_by_method_status_and_transmission() {
        let response = |status| Reply::Response {
            status,
            body: vec![],
        };
        for (reply, code, status, uncertain, retryable) in [
            (response(201), "invalid_response", Some(201), true, false),
            (response(302), "http_status", Some(302), false, false),
            (response(408), "http_status", Some(408), true, true),
            (response(422), "http_status", Some(422), false, false),
            (response(429), "http_status", Some(429), false, true),
            (response(500), "http_status", Some(500), true, true),
            (response(501), "http_status", Some(501), true, false),
            (response(502), "http_status", Some(502), true, true),
            (response(503), "http_status", Some(503), true, true),
            (response(504), "http_status", Some(504), true, true),
            (Reply::Connection, "connection", None, false, true),
            (Reply::Timeout(None), "timeout", None, true, true),
            (
                Reply::Interrupted(Some(200)),
                "connection",
                Some(200),
                true,
                true,
            ),
            (Reply::Tls, "tls", None, false, false),
            (
                Reply::ResponseLimit(200),
                "response_limit",
                Some(200),
                true,
                false,
            ),
            (Reply::RequestLimit, "request_limit", None, false, false),
        ] {
            for post in [true, false] {
                for previous in [true, false] {
                    let failure =
                        classify::<()>(reply.clone(), post, previous, |_| Err("private".into()))
                            .unwrap()
                            .unwrap_err();
                    assert_eq!(
                        (
                            failure.reason.code(),
                            failure.status,
                            failure.uncertain,
                            failure.retryable
                        ),
                        (code, status, post && (previous || uncertain), retryable)
                    );
                    assert!(!failure.message().contains("private"));
                }
            }
        }
    }
}
