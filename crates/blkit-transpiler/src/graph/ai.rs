use super::{GraphStatement, Peer, PeerKind, duration, http::service_name, parse_graph_statement};
use crate::{
    Program, Type,
    compiler::{BodyItem, CompilerError},
    lexer::Token,
};
use chumsky::span::SimpleSpan;
use std::{collections::HashSet, time::Duration};

#[derive(Debug)]
pub struct Task {
    pub service: String,
    pub prompt: String,
    pub timeout: Duration,
    pub inputs: Vec<(String, Type)>,
    // Business result, derived files in declaration order, then diagnostics.
    pub outputs: Vec<(String, Type)>,
    pub files: Vec<Derived>,
}

#[derive(Debug)]
pub struct Derived {
    pub port: String,
    pub source: String,
    pub field: Option<String>,
    pub format: Format,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Markdown,
    Json,
}

pub fn attachment(ty: &Type) -> bool {
    matches!(ty, Type::Named(name) if name=="Attachment")
}

pub(crate) fn declaration(
    source: &str,
    kind: &str,
    name: String,
    span: SimpleSpan,
    body: &[BodyItem],
    program: &mut Program,
) -> Result<(), CompilerError> {
    let error =
        |msg: &str| CompilerError::located(format!("{kind} {name}: {msg}"), span.into_range());
    if kind == "ai_service" {
        if !body.is_empty() || !service_name(&name) || !program.ai_services.insert(name.clone()) {
            return Err(error(
                "expected a unique lowercase service name and empty body",
            ));
        }
        return Ok(());
    }
    let text = |s: SimpleSpan| &source[s.into_range()];
    let mut keys = HashSet::new();
    let mut ports = HashSet::from(["reason".to_string(), "status".to_string()]);
    let mut inputs = Vec::new();
    let mut files = Vec::new();
    let mut result = None;
    let mut service = None;
    let mut prompt = None;
    let mut timeout = Duration::from_secs(60);
    for item in body {
        let BodyItem::Statement(tokens, end) = item else {
            return Err(error("invalid AI property"));
        };
        let Some((_, first)) = tokens.first() else {
            return Err(error("empty AI property"));
        };
        let key = text(*first);
        let invalid = || {
            CompilerError::located(
                format!("invalid or duplicate AI property {key}"),
                first.into_range(),
            )
        };
        if !matches!(key, "input" | "output") && !keys.insert(key) {
            return Err(invalid());
        }
        match (key, &tokens[1..]) {
            ("service", [(Token::Identifier, s)]) if service_name(text(*s)) => {
                service = Some(text(*s).to_owned())
            }
            ("prompt", [(Token::String, s)]) => {
                let literal = text(*s);
                let value = &literal[1..literal.len() - 1];
                if value.trim().is_empty() {
                    return Err(invalid());
                }
                prompt = Some(value.to_owned());
            }
            ("timeout", [(Token::String, s)]) => {
                timeout = duration(text(*s))
                    .ok()
                    .filter(|v| !v.is_zero() && v.as_millis() <= i64::MAX as u128)
                    .ok_or_else(invalid)?;
            }
            (
                "output",
                [
                    (Token::Identifier, port),
                    (Token::Colon, _),
                    (_, ty),
                    (_, from),
                    (Token::Identifier, origin),
                    field @ ..,
                    (_, as_word),
                    (_, format),
                ],
            ) if text(*ty) == "Attachment" && text(*from) == "from" && text(*as_word) == "as" => {
                let port = text(*port).to_owned();
                if !ports.insert(port.clone()) {
                    return Err(invalid());
                }
                let field = match field {
                    [] => None,
                    [(Token::Dot, _), (Token::Identifier, key)] => Some(text(*key).to_owned()),
                    _ => return Err(invalid()),
                };
                let format = match text(*format) {
                    "text" => Format::Text,
                    "markdown" => Format::Markdown,
                    "json" => Format::Json,
                    _ => return Err(invalid()),
                };
                files.push(Derived {
                    port,
                    source: text(*origin).into(),
                    field,
                    format,
                });
            }
            ("input" | "output", _) => {
                let GraphStatement::Port(_, port, ty) =
                    parse_graph_statement(source, tokens, *end)?
                else {
                    return Err(invalid());
                };
                if !ports.insert(port.clone()) {
                    return Err(invalid());
                }
                if key == "input" {
                    inputs.push((port, ty))
                } else if attachment(&ty) || result.replace((port, ty)).is_some() {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    if inputs.is_empty() {
        return Err(error("expected at least one input"));
    }
    let mut outputs = vec![result.ok_or_else(|| error("expected one business output"))?];
    outputs.extend(
        files
            .iter()
            .map(|f| (f.port.clone(), Type::Named("Attachment".into()))),
    );
    outputs.push(("reason".into(), Type::Named("String".into())));
    outputs.push((
        "status".into(),
        Type::Generic("Nullable".into(), Box::new(Type::Named("Number".into()))),
    ));
    let task = Task {
        service: service.ok_or_else(|| error("missing service"))?,
        prompt: prompt.ok_or_else(|| error("missing prompt"))?,
        timeout,
        inputs,
        outputs,
        files,
    };
    program.peer_nodes.push(Peer {
        name,
        kind: PeerKind::Ai(Box::new(task)),
    });
    Ok(())
}

impl Task {
    pub(crate) fn business_output(&self) -> Result<&(String, Type), String> {
        self.outputs
            .first()
            .filter(|_| self.outputs.len() == self.files.len() + 3)
            .ok_or_else(|| "missing AI business output".into())
    }
    pub(crate) fn validate(&self, program: &Program) -> Result<(), String> {
        if !program.ai_services.contains(&self.service) {
            return Err(format!("unknown AI service {}", self.service));
        }
        if program.records.iter().any(|r| r.name == "Attachment")
            || program.enums.iter().any(|r| r.name == "Attachment")
        {
            return Err("Attachment is reserved for AI file bindings".into());
        }
        let business = self.business_output()?;
        let mut budget = 16_384;
        for (name, ty) in self
            .inputs
            .iter()
            .filter(|(_, ty)| !attachment(ty))
            .chain(std::iter::once(business))
        {
            if !supported(ty, program, &mut HashSet::new(), &mut budget)? {
                return Err(format!("unsupported or recursive AI type {ty} on {name}"));
            }
        }
        let (port, ty) = business;
        for file in &self.files {
            let valid = match (&file.format, &file.field, ty) {
                (Format::Json, field, _) => field.is_none(),
                (_, None, Type::Named(t)) => t == "String",
                (_, Some(field), Type::Named(t)) => program
                    .records
                    .iter()
                    .find(|r| r.name == *t)
                    .is_some_and(|r| {
                        r.fields.iter().any(|(key, ty)| {
                            key == field && matches!(ty,Type::Named(s) if s=="String")
                        })
                    }),
                _ => false,
            };
            if file.source != *port || !valid {
                return Err(format!("invalid derived attachment {}", file.port));
            }
        }
        Ok(())
    }
}

// Charge every expansion, even when multiple fields refer to one declaration.
// Stop before allocating an exponentially expanded JSON schema.
fn supported(
    ty: &Type,
    program: &Program,
    active: &mut HashSet<String>,
    budget: &mut usize,
) -> Result<bool, String> {
    if active.len() > 64 || *budget == 0 {
        return Err("AI schema exceeds the expansion limit".into());
    }
    *budget -= 1;
    match ty {
        Type::Named(name) if matches!(name.as_str(), "String" | "Bool" | "Number") => Ok(true),
        Type::Named(name) => {
            let Some(record) = program.records.iter().find(|r| r.name == *name) else {
                return Ok(false);
            };
            if !active.insert(name.clone()) {
                return Ok(false);
            }
            for (_, ty) in &record.fields {
                if !supported(ty, program, active, budget)? {
                    return Ok(false);
                }
            }
            active.remove(name);
            Ok(true)
        }
        Type::Generic(name, inner) => Ok(matches!(name.as_str(), "List" | "Nullable")
            && supported(inner, program, active, budget)?),
    }
}
