//! One immutable service registry and HTTPS client per live worker. Only the
//! scheduler can dispatch an attempt. Configuration errors name fields only.

use super::{Attempt, BODY_LIMIT, Reply, Service, URL_LIMIT};
use crate::environment::Environment;
use reqwest::{
    Client, Url,
    header::{
        ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, HeaderMap, HeaderValue,
    },
};
use rustls::{ClientConfig, RootCertStore};
use std::{collections::HashMap, error::Error, path::Path};

const ALLOWED: &str = "BLKIT_HTTP_ALLOWED_ORIGINS";

#[derive(Clone)]
pub struct Live {
    client: Client,
    services: HashMap<&'static str, Endpoint>,
}

#[derive(Clone)]
struct Endpoint {
    origin: String,
    authorization: Option<HeaderValue>,
}

fn canonical_origin(input: &str) -> Option<String> {
    // Inspect the spelling first. URL parsing alone would silently remove
    // dot segments, empty user information, backslashes and control characters.
    let (scheme, rest) = input.split_once("://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.ends_with(':')
        || authority.contains(['/', '@', '\\', '?', '#', '%'])
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = Url::parse(input).ok()?;
    if let Some(domain) = url.domain() {
        rustls::pki_types::DnsName::try_from(domain).ok()?;
    }
    (url.port() != Some(0)).then(|| url.origin().ascii_serialization())
}

fn required<'a>(env: &'a Environment, field: &str) -> Result<&'a str, String> {
    env.get(field)
        .ok()
        .flatten()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{field} is required and must be valid UTF-8"))
}

fn bearer(path: &str) -> Option<HeaderValue> {
    let token = std::fs::read_to_string(path).ok()?;
    let token = token
        .strip_suffix("\r\n")
        .or_else(|| token.strip_suffix('\n'))
        .unwrap_or(&token);
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut header = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
    header.set_sensitive(true);
    Some(header)
}

impl Live {
    /// Resolve only the services used by this executable, using platform
    /// certificate roots and the optional operator-selected settings file.
    pub fn load(services: &[Service], env_file: Option<&Path>) -> Result<Self, String> {
        let env = Environment::load(env_file, std::env::vars_os())?;
        Self::from_environment(services, &env)
    }

    pub(super) fn from_environment(
        services: &[Service],
        env: &Environment,
    ) -> Result<Self, String> {
        let native = rustls_native_certs::load_native_certs();
        let mut roots = RootCertStore::empty();
        let (loaded, invalid) = roots.add_parsable_certificates(native.certs);
        if loaded == 0 || invalid != 0 || !native.errors.is_empty() {
            return Err(
                "HTTP platform trust unavailable, check SSL_CERT_FILE and SSL_CERT_DIR".into(),
            );
        }
        Self::new(services, env, roots)
    }

    fn new(services: &[Service], env: &Environment, roots: RootCertStore) -> Result<Self, String> {
        let allowed = required(env, ALLOWED)?
            .split(',')
            .map(|value| canonical_origin(value.trim()).ok_or_else(|| format!("invalid {ALLOWED}")))
            .collect::<Result<Vec<_>, _>>()?;
        let mut endpoints: HashMap<&str, Endpoint> = HashMap::new();
        for service in services {
            let prefix = format!("BLKIT_HTTP_{}", service.name.to_ascii_uppercase());
            if let Some(endpoint) = endpoints.get(service.name) {
                if endpoint.authorization.is_some() != service.bearer {
                    return Err(format!("conflicting authentication for {prefix}"));
                }
                continue;
            }
            let base = format!("{prefix}_BASE_URL");
            let origin = canonical_origin(required(env, &base)?)
                .filter(|value| allowed.contains(value))
                .ok_or_else(|| format!("{base} must be an HTTPS origin in {ALLOWED}"))?;
            let authorization = if service.bearer {
                let pin = format!("{prefix}_ORIGIN");
                if canonical_origin(required(env, &pin)?).as_ref() != Some(&origin) {
                    return Err(format!("{pin} must match {base}"));
                }
                let field = format!("{prefix}_TOKEN_FILE");
                Some(bearer(required(env, &field)?).ok_or_else(|| {
                    format!("{field} must name a readable single-line bearer token")
                })?)
            } else {
                None
            };
            endpoints.insert(
                service.name,
                Endpoint {
                    origin,
                    authorization,
                },
            );
        }
        let tls =
            ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
                .with_safe_default_protocol_versions()
                .map_err(|_| "HTTP TLS configuration unavailable")?
                .with_root_certificates(roots)
                .with_no_client_auth();
        let client = Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(true)
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            // Hyper can retry a cancelled checkout of a reused connection.
            .pool_max_idle_per_host(0)
            .no_proxy()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .build()
            .map_err(|_| "HTTP client configuration unavailable")?;
        Ok(Self {
            client,
            services: endpoints,
        })
    }

    fn endpoint(&self, service: Service) -> Option<&Endpoint> {
        self.services
            .get(service.name)
            .filter(|e| e.authorization.is_some() == service.bearer)
    }

    /// Canonical deployment identity for the durable request fingerprint.
    pub fn origin(&self, service: Service) -> Result<&str, String> {
        self.endpoint(service)
            .map(|e| e.origin.as_str())
            .ok_or_else(|| "unconfigured HTTP service".into())
    }

    pub(crate) async fn send(&self, attempt: Attempt) -> Reply {
        let request = attempt.request;
        let Some(endpoint) = self.endpoint(request.service) else {
            return Reply::Configuration;
        };
        let mut url = format!("{}{}", endpoint.origin, request.path);
        if !request.query.is_empty() {
            url.push('?');
            url.push_str(&request.query);
        }
        if url.len() > URL_LIMIT
            || request
                .body
                .as_ref()
                .is_some_and(|body| body.len() > BODY_LIMIT)
        {
            return Reply::RequestLimit;
        }
        if !request.path.starts_with('/') || request.timeout.is_zero() {
            return Reply::Configuration;
        }
        let mut builder = if let Some(body) = request.body {
            let mut builder = self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(body);
            if request.provider {
                builder = builder.header("Idempotency-Key", attempt.operation);
            }
            builder
        } else {
            self.client.get(url)
        };
        if let Some(token) = &endpoint.authorization {
            builder = builder.header(AUTHORIZATION, token.clone());
        }
        let mut response = match builder
            .header(ACCEPT_ENCODING, "identity")
            .timeout(request.timeout)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => return failed(&error),
        };
        let status = response.status().as_u16();
        let mut body = Vec::new();
        if !response.status().is_success() {
            // A definitive status never needs an error payload or Location.
            return Reply::Response { status, body };
        }
        if !json_identity(response.headers()) {
            return Reply::InvalidResponse(status);
        }
        if response
            .content_length()
            .is_some_and(|n| n > BODY_LIMIT as u64)
        {
            return Reply::ResponseLimit(status);
        }
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= BODY_LIMIT - body.len() => {
                    body.extend_from_slice(&chunk)
                }
                Ok(Some(_)) => return Reply::ResponseLimit(status),
                Ok(None) => return Reply::Response { status, body },
                Err(error) if error.is_timeout() => return Reply::Timeout(Some(status)),
                Err(_) => return Reply::Interrupted(Some(status)),
            }
        }
    }
}

fn json_identity(headers: &HeaderMap) -> bool {
    let mut types = headers.get_all(CONTENT_TYPE).iter();
    let Some(media) = types
        .next()
        .and_then(|v| v.to_str().ok()?.parse::<mime::Mime>().ok())
    else {
        return false;
    };
    types.next().is_none()
        && media.type_() == mime::APPLICATION
        && (media.suffix().unwrap_or(media.subtype()) == mime::JSON)
        && headers
            .get_all(CONTENT_ENCODING)
            .iter()
            .all(|v| v.as_bytes().eq_ignore_ascii_case(b"identity"))
}

fn failed(error: &reqwest::Error) -> Reply {
    if error.is_builder() {
        return Reply::Configuration;
    }
    if error.is_timeout() {
        return Reply::Timeout(None);
    }
    if !error.is_connect() {
        return Reply::Interrupted(None);
    }
    // TLS handshake errors may be nested inside multiple io::Error wrappers.
    // Inspect the typed causes only, never format the request or error chain.
    let mut cause = error.source();
    while let Some(err) = cause {
        if err.is::<rustls::Error>() {
            return Reply::Tls;
        }
        cause = match err
            .downcast_ref::<std::io::Error>()
            .and_then(|io| io.get_ref())
        {
            Some(inner) => Some(inner),
            None => err.source(),
        };
    }
    Reply::Connection
}

#[cfg(test)]
mod tests;
