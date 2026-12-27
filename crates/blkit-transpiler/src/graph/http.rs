use super::{GraphStatement, Peer, PeerKind, duration, parse_graph_statement};
use crate::{
    Program, RetryPolicy, Type,
    compiler::{BodyItem, CompilerError},
    lexer::Token,
};
use chumsky::span::SimpleSpan;
use std::{collections::HashSet, time::Duration};

#[derive(Debug)]
pub struct Request {
    pub service: String,
    pub path: String,
    pub post: bool,
    pub mapping: Vec<(String, String)>,
    pub provider: bool,
    pub timeout: Duration,
    pub retry: Option<RetryPolicy>,
    pub inputs: Vec<(String, Type)>,
    // The success port followed by the two exceptional ports.
    pub outputs: Vec<(String, Type)>,
}

pub fn valid_path(path: &str) -> bool {
    path == "/"
        || path.strip_prefix('/').is_some_and(|tail| {
            tail.split('/').all(|segment| {
                !matches!(segment, "" | "." | "..")
                    && segment
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            })
        })
}

pub(super) fn service_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn positive(value: &str, span: SimpleSpan) -> Result<Duration, CompilerError> {
    duration(value)
        .ok()
        .filter(|d| !d.is_zero() && d.as_millis() <= i64::MAX as u128)
        .ok_or_else(|| {
            CompilerError::located(
                "HTTP duration must be positive and fit milliseconds",
                span.into_range(),
            )
        })
}

pub(crate) fn declaration(
    source: &str,
    kind: &str,
    name: String,
    span: SimpleSpan,
    body: &[BodyItem],
    program: &mut Program,
) -> Result<(), CompilerError> {
    let error = |message: &str| {
        CompilerError::located(format!("{kind} {name}: {message}"), span.into_range())
    };
    let text = |s: SimpleSpan| &source[s.into_range()];
    if kind == "http_service" {
        if !service_name(&name) || program.http_services.contains_key(&name) {
            return Err(error("invalid or duplicate service name"));
        }
        let bearer = match body {
            [] => false,
            [BodyItem::Statement(tokens, _)]
                if tokens.iter().map(|(_, s)| text(*s)).eq(["auth", "bearer"]) =>
            {
                true
            }
            _ => return Err(error("expected auth bearer or an empty declaration")),
        };
        program.http_services.insert(name, bearer);
        return Ok(());
    }
    let mut seen = HashSet::new();
    let mut inputs = vec![];
    let mut outputs = vec![];
    let mut service = None;
    let mut path = None;
    let mut post = None;
    let mut provider = false;
    let mut timeout = Duration::from_secs(10);
    let mut retry = None;
    let mut mapping = vec![];
    for item in body {
        let BodyItem::Statement(tokens, end) = item else {
            return Err(error("invalid HTTP property"));
        };
        let Some((_, first)) = tokens.first() else {
            return Err(error("empty property"));
        };
        let key = text(*first);
        let invalid = || {
            CompilerError::located(
                format!("invalid or duplicate HTTP property {key}"),
                first.into_range(),
            )
        };
        if key != "input" && !seen.insert(key) {
            return Err(invalid());
        }
        match (key, &tokens[1..]) {
            ("method", [(_, s)]) => {
                post = Some(match text(*s) {
                    "POST" => true,
                    "GET" => false,
                    _ => return Err(invalid()),
                })
            }
            ("service", [(Token::Identifier, s)]) if service_name(text(*s)) => {
                service = Some(text(*s).to_owned())
            }
            ("idempotency", [(_, s)]) if text(*s) == "provider" => provider = true,
            ("path", [(Token::String, s)]) => {
                let value = &text(*s)[1..text(*s).len() - 1];
                if !valid_path(value) {
                    return Err(invalid());
                }
                path = Some(value.to_owned());
            }
            ("timeout", [(Token::String, s)]) => timeout = positive(text(*s), *s)?,
            (
                "query" | "body",
                [
                    (Token::OpenBrace, _),
                    items @ ..,
                    (Token::CloseBrace, close),
                ],
            ) if close == end => {
                let mut entries = items;
                while !entries.is_empty() {
                    let [
                        (token, k),
                        (Token::Colon, _),
                        (Token::Identifier, v),
                        rest @ ..,
                    ] = entries
                    else {
                        return Err(invalid());
                    };
                    let wire = match token {
                        Token::Identifier => text(*k).to_owned(),
                        Token::String => {
                            serde_json::from_str::<String>(text(*k)).map_err(|_| invalid())?
                        }
                        _ => return Err(invalid()),
                    };
                    if mapping.iter().any(|(key, _)| key == &wire) {
                        return Err(invalid());
                    }
                    mapping.push((wire, text(*v).to_owned()));
                    entries = match rest {
                        [] => break,
                        [(Token::Comma, _), more @ ..] if !more.is_empty() => more,
                        _ => return Err(invalid()),
                    };
                }
            }
            ("input" | "output" | "retry", _) => match parse_graph_statement(source, tokens, *end)?
            {
                GraphStatement::Port(_, port, ty) => {
                    if matches!(port.as_str(), "reason" | "status")
                        || inputs.iter().chain(&outputs).any(|(p, _)| p == &port)
                    {
                        return Err(invalid());
                    }
                    if key == "input" {
                        inputs.push((port, ty))
                    } else {
                        outputs.push((port, ty))
                    }
                }
                GraphStatement::Retry(max, (window, w), (delay, d))
                    if max > 0 && max < u32::MAX =>
                {
                    retry = Some(RetryPolicy {
                        max_retries: max,
                        retry_for: positive(&window, w)?,
                        retry_delay: positive(&delay, d)?,
                        backoff: "exponential",
                    })
                }
                _ => return Err(invalid()),
            },
            _ => return Err(invalid()),
        }
    }
    let post = post.ok_or_else(|| error("missing method"))?;
    if seen.contains("body") != post
        || (post && seen.contains("query"))
        || (!post && provider)
        || (post && retry.is_some() && !provider)
    {
        return Err(error(
            "incompatible mapping, idempotency or retry policy for method",
        ));
    }
    if outputs.len() != 1 {
        return Err(error("expected one success output"));
    }
    outputs.push(("reason".into(), Type::Named("String".into())));
    outputs.push((
        "status".into(),
        Type::Generic("Nullable".into(), Box::new(Type::Named("Number".into()))),
    ));
    let request = Request {
        service: service.ok_or_else(|| error("missing service"))?,
        path: path.ok_or_else(|| error("missing path"))?,
        post,
        mapping,
        provider,
        timeout,
        retry,
        inputs,
        outputs,
    };
    program.peer_nodes.push(Peer {
        name,
        kind: PeerKind::Http(Box::new(request)),
    });
    Ok(())
}

impl Request {
    pub(crate) fn validate(&self, program: &Program) -> Result<(), String> {
        if !program.http_services.contains_key(&self.service) {
            return Err(format!("unknown HTTP service {}", self.service));
        }
        for (_, port) in &self.mapping {
            let (_, ty) = self
                .inputs
                .iter()
                .find(|(name, _)| name == port)
                .ok_or_else(|| format!("unknown mapped input {port}"))?;
            if !self.post && !scalar(ty) {
                return Err(format!("query input {port} must be a non-null scalar"));
            }
        }
        let mut seen = HashSet::new();
        for (name, ty) in self.inputs.iter().chain(&self.outputs) {
            if !supported(ty, program, &mut seen) {
                return Err(format!("unsupported HTTP type {ty} on {name}"));
            }
        }
        Ok(())
    }
}

fn scalar(ty: &Type) -> bool {
    matches!(ty,Type::Named(n) if matches!(n.as_str(),"String"|"Bool"|"Number"))
}

fn supported(ty: &Type, program: &Program, seen: &mut HashSet<String>) -> bool {
    match ty {
        _ if scalar(ty) => true,
        Type::Named(name) => program
            .records
            .iter()
            .find(|r| r.name == *name)
            .is_some_and(|r| {
                !seen.insert(name.clone())
                    || r.fields.iter().all(|(_, ty)| supported(ty, program, seen))
            }),
        Type::Generic(kind, inner) => {
            matches!(kind.as_str(), "List" | "Nullable") && supported(inner, program, seen)
        }
    }
}
