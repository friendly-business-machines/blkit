//! One bounded HTTP exchange. The scheduler owns the invocation deadline.
use super::{Live, Reason, Reply};
use crate::inference::{MAX_REQUEST, MAX_RESPONSE};
use reqwest::header::{ACCEPT_ENCODING, CONTENT_TYPE};

impl Live {
    pub(super) async fn submit(&self, bytes: Vec<u8>) -> Reply {
        let binding = &self.endpoint.binding;
        if bytes.len() > binding.max_request.min(MAX_REQUEST) {
            return Reply::error(Reason::RequestLimit, None);
        }
        let headers = match self
            .endpoint
            .request_headers_at(&bytes, std::time::SystemTime::now)
            .await
        {
            Ok(headers) => headers,
            Err(reason) => return Reply::error(reason, None),
        };
        let request = self
            .client
            .post(&binding.destination)
            .headers(headers)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT_ENCODING, "identity")
            .body(bytes);
        let mut response = match request.send().await {
            Ok(response) => response,
            Err(err) => {
                let reason = if err.is_timeout() {
                    Reason::Timeout
                } else if err.is_connect() {
                    Reason::Connection
                } else if err.is_builder() {
                    Reason::InvalidInput
                } else {
                    Reason::Interrupted
                };
                return Reply::error(reason, None);
            }
        };
        let status = response.status().as_u16();
        let failure = |reason| Reply::error(reason, Some(status));
        let azure_error = self.endpoint.is_azure() && status == 400;
        if !response.status().is_success() && !azure_error {
            return failure(match status {
                401 | 403 => Reason::Authentication,
                429 => Reason::RateLimited,
                408 | 500..=599 => Reason::Interrupted,
                _ => Reason::Rejected,
            });
        }
        let failure = |reason| {
            failure(if azure_error {
                Reason::Rejected
            } else {
                reason
            })
        };
        if !crate::transport::json_identity(response.headers()) {
            return failure(Reason::InvalidResponse);
        }
        let limit = binding.max_response.min(MAX_RESPONSE);
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return failure(Reason::ResponseLimit);
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= limit - body.len() => {
                    body.extend_from_slice(&chunk)
                }
                Ok(Some(_)) => return failure(Reason::ResponseLimit),
                Ok(None) if azure_error => {
                    let reason = if super::cloud::azure_filter(&body) {
                        Reason::Refused
                    } else {
                        Reason::Rejected
                    };
                    return Reply::error(reason, Some(status));
                }
                Ok(None) => {
                    return Reply {
                        status: Some(status),
                        ..Reply::completed(body)
                    };
                }
                Err(err) if err.is_timeout() => return failure(Reason::Timeout),
                Err(_) => return failure(Reason::Interrupted),
            }
        }
    }
}
