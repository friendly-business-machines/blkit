//! Live inference configuration. Bind credentials only after destination validation.
use super::worker::{Adapter, Binding, Reason, Registry, Reply, Request, ServiceKey};
use crate::environment::Environment;
use crate::transport::canonical_origin;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::PathBuf,
};
use std::{future::Future, pin::Pin, sync::Arc};

const ALLOWED: &str = "BLKIT_AI_ALLOWED_ORIGINS";
const OPENAI: &str = "https://api.openai.com";
const ANTHROPIC: &str = "https://api.anthropic.com";
const GEMINI: &str = "https://generativelanguage.googleapis.com";
const XAI: &str = "https://api.grok.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    Responses,
    Chat,
    Messages,
    Gemini,
    Grok,
}

struct Endpoint {
    binding: Binding,
    headers: HeaderMap,
    protocol: Protocol,
    images: bool,
    pdf: bool,
}

fn origin(input: &str) -> Option<String> {
    if let Some(value) = canonical_origin(input) {
        return Some(value);
    }
    // Never let URL normalization turn an integer, shorthand or hostname into loopback.
    let rest = input.strip_prefix("http://")?;
    canonical_origin(&format!("https://{rest}"))?;
    let host = rest.strip_suffix('/').unwrap_or(rest);
    let ip = if host.starts_with('[') {
        host.strip_prefix('[')?.split_once(']')?.0
    } else {
        host.split(':').next()?
    };
    if !ip.parse::<std::net::IpAddr>().ok()?.is_loopback() {
        return None;
    }
    Some(
        reqwest::Url::parse(input)
            .ok()?
            .origin()
            .ascii_serialization(),
    )
}

struct Settings<'a> {
    fields: BTreeMap<&'a str, &'a str>,
    prefix: String,
}
impl<'a> Settings<'a> {
    fn required(&mut self, name: &str) -> Result<&'a str, String> {
        self.fields
            .remove(name)
            .ok_or_else(|| format!("{}_{} is required", self.prefix, name))
    }

    fn resolve(
        mut self,
        allowed: &[String],
        keys: &mut BTreeSet<PathBuf>,
    ) -> Result<Endpoint, String> {
        let backend = self.required("BACKEND")?;
        let model = self.required("MODEL")?;
        if model.len() > 256
            || !model.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err("invalid AI model identifier".into());
        }
        let base = origin(self.required("ORIGIN")?)
            .filter(|v| allowed.contains(v))
            .ok_or("unapproved AI origin")?;
        let (protocol, path, auth) = match (backend, base.as_str()) {
            ("openai", dest) if ![ANTHROPIC, GEMINI, XAI].contains(&dest) => {
                let auth = self
                    .fields
                    .remove("AUTH")
                    .or((dest == OPENAI).then_some("bearer"))
                    .ok_or("custom AI origin requires explicit authentication mode")?;
                let auth = match auth {
                    "none" if dest != OPENAI => "none",
                    "bearer" if dest.starts_with("https://") => "bearer",
                    _ => return Err("invalid OpenAI authentication".into()),
                };
                match self.fields.remove("PROTOCOL").unwrap_or("responses") {
                    "responses" => (Protocol::Responses, "/v1/responses".to_owned(), auth),
                    "chat-completions" => (Protocol::Chat, "/v1/chat/completions".to_owned(), auth),
                    _ => return Err("invalid OpenAI protocol".into()),
                }
            }
            ("anthropic", ANTHROPIC) => {
                (Protocol::Messages, "/v1/messages".to_owned(), "x-api-key")
            }
            ("gemini", GEMINI) => (
                Protocol::Gemini,
                format!("/v1beta/models/{model}:generateContent"),
                "x-goog-api-key",
            ),
            ("xai", XAI) => (Protocol::Grok, "/v1/responses".to_owned(), "bearer"),
            _ => return Err("invalid AI backend or destination".into()),
        };
        let (mut images, mut pdf) = (false, false);
        if let Some(media) = self.fields.remove("MEDIA") {
            for kind in media.split(',') {
                match kind {
                    "images" if !images => images = true,
                    "pdf" if !pdf && !matches!(protocol, Protocol::Grok | Protocol::Chat) => {
                        pdf = true
                    }
                    _ => return Err("unsupported AI media setting".into()),
                }
            }
        }
        let key = if auth == "none" {
            None
        } else {
            if canonical_origin(self.required("KEY_ORIGIN")?).as_ref() != Some(&base) {
                return Err("invalid AI credential binding".into());
            }
            Some(self.required("KEY_FILE")?)
        };
        if !self.fields.is_empty() {
            return Err(format!("unsupported setting for {}", self.prefix));
        }
        let mut headers = HeaderMap::new();
        if let Some(key) = key {
            let token = secret(key, keys)?;
            let (name, value) = if auth == "bearer" {
                (AUTHORIZATION, format!("Bearer {token}"))
            } else {
                (reqwest::header::HeaderName::from_static(auth), token)
            };
            let mut value = HeaderValue::from_str(&value).map_err(|_| "invalid AI key")?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        if protocol == Protocol::Messages {
            headers.insert("anthropic-version", HeaderValue::from_static("2026-10-21"));
        }
        let binding = Binding::new(backend, &format!("{base}{path}"), model);
        Ok(Endpoint {
            binding,
            protocol,
            headers,
            images,
            pdf,
        })
    }
}

fn secret(path: &str, keys: &mut BTreeSet<PathBuf>) -> Result<String, String> {
    const INVALID: &str = "invalid AI credential file";
    let path = std::fs::canonicalize(path).map_err(|_| INVALID)?;
    if !path.is_file() || !keys.insert(path.clone()) {
        return Err(INVALID.into());
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(16387).read_to_string(&mut text))
        .map_err(|_| INVALID)?;
    let token = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(&text);
    if token.is_empty() || token.len() > 16384 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(INVALID.into());
    }
    Ok(token.to_owned())
}

fn configure(
    names: impl IntoIterator<Item = ServiceKey>,
    env: &Environment,
) -> Result<BTreeMap<ServiceKey, Endpoint>, String> {
    let mut active = BTreeMap::new();
    for key in names {
        let prefix = format!("BLKIT_AI_{}_", key.2.to_ascii_uppercase());
        if let Some(old) = active.insert(prefix, key)
            && key != old
        {
            return Err("ambiguous AI service across namespaces or versions".into());
        }
    }
    if active.is_empty() {
        return Ok(BTreeMap::new());
    }
    let allowed = env
        .get(ALLOWED)
        .ok()
        .flatten()
        .ok_or("missing BLKIT_AI_ALLOWED_ORIGINS")?
        .split(',')
        .map(|v| origin(v.trim()).ok_or("invalid BLKIT_AI_ALLOWED_ORIGINS"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut services = BTreeMap::new();
    for (prefix, key) in &active {
        services.insert(
            *key,
            Settings {
                prefix: prefix.trim_end_matches('_').to_owned(),
                fields: BTreeMap::new(),
            },
        );
    }
    for name in env.names().filter(|n| *n != ALLOWED) {
        let mut matches = active
            .iter()
            .filter_map(|(prefix, key)| name.strip_prefix(prefix).map(|field| (key, field)));
        let Some((key, field)) = matches.next() else {
            continue;
        };
        let (key, field) = if let Some(longer) = matches.next_back() {
            if field == "KEY_ORIGIN" {
                return Err("ambiguous AI service setting".into());
            }
            longer
        } else {
            (key, field)
        };
        let value = env
            .get(name)
            .ok()
            .flatten()
            .filter(|v| !v.is_empty())
            .ok_or("empty or invalid AI service setting")?;
        services
            .get_mut(key)
            .expect("active service")
            .fields
            .insert(field, value);
    }
    let mut keys = BTreeSet::new();
    services
        .into_iter()
        .map(|(key, settings)| Ok((key, settings.resolve(&allowed, &mut keys)?)))
        .collect()
}

mod decode;
mod encode;
#[cfg(test)]
mod tests;
mod transport;

pub(super) fn registry(
    definitions: &[crate::compiled_graph::Executable],
    env: &Environment,
) -> Result<Registry, String> {
    let keys = definitions
        .iter()
        .flat_map(|g| g.scope.contracts())
        .map(|c| c.key());
    services(keys, env)
}

pub(super) fn services(
    keys: impl IntoIterator<Item = ServiceKey>,
    env: &Environment,
) -> Result<Registry, String> {
    let endpoints = configure(keys, env)?;
    let mut registry = Registry::default();
    if endpoints.is_empty() {
        return Ok(registry);
    }
    let roots = crate::transport::native_roots()?;
    for (key, endpoint) in endpoints {
        let tls = endpoint.binding.destination.starts_with("https://");
        let client = crate::transport::client_builder(roots.clone(), tls)?
            .build()
            .map_err(|_| "AI client unavailable")?;
        registry.insert(key, Arc::new(Live { client, endpoint }))?;
    }
    Ok(registry)
}

struct Live {
    client: reqwest::Client,
    endpoint: Endpoint,
}
impl Adapter for Live {
    fn binding(&self) -> Binding {
        self.endpoint.binding.clone()
    }
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Reply> + Send + '_>> {
        Box::pin(async move {
            let bytes = match self.endpoint.encode(request) {
                Ok(bytes) => bytes,
                Err(reason) => return Reply::error(reason, None),
            };
            self.endpoint.protocol.decode(self.submit(bytes).await)
        })
    }
}
