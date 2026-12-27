//! Development-only fixture compiler. The generated application receives a script,
//! never the fixture parser or the source of unrelated scenarios.
mod inference;
use crate::{
    CompilerError, Program, Type,
    fixtures::{Parser, ResultOf},
    graph::{PeerKind, duration},
    lexer::Token,
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

/// Compile only the selected files against the merged application scopes.
pub fn compile(programs: &[Program], paths: &[PathBuf]) -> Result<String, CompilerError> {
    compile_in(programs, paths, None)
}

pub(crate) fn compile_in(
    programs: &[Program],
    paths: &[PathBuf],
    root: Option<&std::path::Path>,
) -> ResultOf<String> {
    let mut fixtures = Vec::new();
    for path in paths {
        let name = path.to_string_lossy();
        let source = fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
        let mut parser = Parser::new(&source);
        parser
            .file(
                &root
                    .and_then(|base| path.strip_prefix(base).ok())
                    .unwrap_or(path)
                    .to_string_lossy(),
                programs,
                &mut fixtures,
                path,
                root,
            )
            .map_err(|mut error| {
                // Include the line even in plain CLI diagnostics. Don't echo a line
                // containing a literal request or response.
                error.source_name = name.into_owned();
                if let Some(span) = &error.span {
                    error.message = format!("line {}: {}", parser.line(span.start), error.message);
                }
                error
            })?;
    }
    Ok(Value::Array(fixtures).to_string())
}

impl Parser<'_> {
    fn file(
        &mut self,
        file: &str,
        programs: &[Program],
        fixtures: &mut Vec<Value>,
        path: &std::path::Path,
        root: Option<&std::path::Path>,
    ) -> ResultOf<()> {
        let program = self.scope(programs)?;
        let (namespace, version) = (&program.namespace, &program.version);
        while !self.finished() {
            self.expect("mock")?;
            let span = self.span();
            let name = self.take(Token::Identifier)?;
            let line = self.line(span.start);
            let column = self.column(span.start);
            let location = format!("{file}:{line}:{column}");
            let target = program
                .peer_nodes
                .iter()
                .find(|p| p.name == name)
                .map(|p| &p.kind);
            if let Some(PeerKind::Ai(task)) = target {
                let mut script = self.inference_mock(program, task, path, root)?;
                script["peer"] = json!([namespace, version, name]);
                script["location"] = json!(location);
                if fixtures
                    .iter()
                    .any(|other| inference::overlaps(other, &script))
                {
                    return Err(CompilerError::located("ambiguous AI mock matchers", span));
                }
                fixtures.push(script);
                continue;
            }
            let Some(PeerKind::Http(http)) = target else {
                return Err(CompilerError::located(
                    "mock target must be a declared http_request or ai_task",
                    span,
                ));
            };
            self.expect("{")?;
            self.expect("when")?;
            let matcher = self.object(0, |key, value, span| {
                let Some((_, ty)) = http.inputs.iter().find(|(port, _)| port == key) else {
                    return Err(CompilerError::located(
                        format!("unknown input on {name}"),
                        span,
                    ));
                };
                if !matches_type(program, ty, value) {
                    return Err(CompilerError::located(
                        format!("expected {ty} for {name}.{key}"),
                        span,
                    ));
                }
                Ok(())
            })?;
            if matcher.is_empty() && !http.inputs.is_empty() {
                return Err(CompilerError::located(
                    format!("expected an input matcher for {name}"),
                    span,
                ));
            }
            let mut events = Vec::new();
            while events.is_empty() || !self.eat("}") {
                events.push(self.event()?);
            }
            fixtures.push(json!({
                "location": location,
                "peer": [namespace, version, name],
                "when": matcher,
                "events": events,
            }));
        }
        Ok(())
    }

    fn event(&mut self) -> ResultOf<Value> {
        let delay_ms = if self.eat("delay") {
            let span = self.span();
            let millis = duration(self.take(Token::String)?)
                .map_err(|_| CompilerError::located("invalid mock delay", span))?
                .as_millis();
            self.expect(";")?;
            millis as u64
        } else {
            0
        };
        let span = self.span();
        let result = match self.take(Token::Identifier)? {
            event @ ("timeout" | "connection_failure") => {
                self.expect(";")?;
                json!(event)
            }
            "respond" => {
                let mut response = self.object(0, |_, _, _| Ok(()))?;
                let status = response
                    .remove("status")
                    .and_then(|n| n.as_u64())
                    .filter(|n| (100..=599).contains(n))
                    .ok_or_else(|| {
                        CompilerError::located("expected HTTP status 100..599", span.clone())
                    })?;
                let body = match (response.remove("body"), response.remove("raw")) {
                    (Some(body), None) if response.is_empty() => body.to_string(),
                    (None, Some(Value::String(raw))) if response.is_empty() => raw,
                    _ => {
                        return Err(CompilerError::located(
                            "expected status and either body or a raw string",
                            span,
                        ));
                    }
                };
                json!({"respond":{"status":status,"body":body}})
            }
            _ => {
                return Err(CompilerError::located(
                    "expected respond, timeout or connection_failure",
                    span,
                ));
            }
        };
        Ok(json!({"delay_ms":delay_ms,"result":result}))
    }
}

// Keep Number literals numeric through compilation so even nested matchers can
// distinguish a decimal from a string with similar digits.
fn matches_type(program: &Program, ty: &Type, value: &Value) -> bool {
    match ty {
        Type::Named(n) if n == "String" => value.is_string(),
        Type::Named(n) if n == "Bool" => value.is_boolean(),
        Type::Named(n) if n == "Number" => value
            .as_number()
            .is_some_and(|n| crate::fixtures::decimal(&n.to_string()).is_some()),
        Type::Named(name) => program
            .records
            .iter()
            .find(|r| r.name == *name)
            .is_some_and(|r| {
                value.as_object().is_some_and(|obj| {
                    obj.len() == r.fields.len()
                        && r.fields
                            .iter()
                            .all(|(k, ty)| obj.get(k).is_some_and(|v| matches_type(program, ty, v)))
                })
            }),
        Type::Generic(n, inner) if n == "Nullable" => {
            value.is_null() || matches_type(program, inner, value)
        }
        Type::Generic(n, inner) if n == "List" => value
            .as_array()
            .is_some_and(|list| list.iter().all(|v| matches_type(program, inner, v))),
        _ => false,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    const HEADER: &str = "namespace shipping; version \"1\";\n";
    fn compile_files(files: &[&str]) -> Result<String, CompilerError> {
        let program = crate::parse(&format!(
            "{HEADER}{}",
            r#"
            Parcel = {weight: Number, insured: Bool, note: String?};
            http_service carrier {}
            start_event start {}
            http_request quote {
                input postcode: String; input weight: Number; input parcels: List<Parcel>;
                method POST; service carrier; path "/quotes"; body {weight: weight}
                output result: String;
            }
            http_request ping {
                method GET; service carrier; path "/ping"; output result: Bool;
            }
        "#
        ))
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let paths = files
            .iter()
            .enumerate()
            .map(|(i, body)| {
                let path = dir.path().join(format!("{i}.mock.bl"));
                fs::write(&path, format!("{HEADER}{body}")).unwrap();
                path
            })
            .collect::<Vec<_>>();
        compile(&[program], &paths)
    }

    #[test]
    fn multiple_files_and_typed_script() {
        let config = compile_files(&[
            r#"mock quote {
               when {postcode: "0800", weight: 4.2, parcels: [{insured: false, weight: -1, note: null}]}
               delay "250ms"; respond { status: 503, body: {} }
               timeout;
               respond { status: 200, raw: "{\"bad\": " }
            }
            mock quote { when { postcode: "9999" } respond {body: {"error": "unsupported"}, status: 422} }"#,
            "mock ping { when {} connection_failure; }"
        ]).unwrap();
        let records: Vec<Value> = serde_json::from_str(&config).unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0]["peer"], json!(["shipping", "1", "quote"]));
        assert!(
            records[0]["location"]
                .as_str()
                .unwrap()
                .ends_with("0.mock.bl:2:6")
        );
        assert_eq!(records[0]["when"]["weight"], json!(4.2));
        assert_eq!(
            records[0]["events"],
            json!([
                {"delay_ms":250, "result":{"respond":{"status":503,"body":"{}"}}},
                {"delay_ms":0, "result":"timeout"},
                {"delay_ms":0, "result":{"respond":{"status":200,"body":"{\"bad\": "}}}
            ])
        );
        assert_eq!(records[1]["when"], json!({"postcode":"9999"}));
        assert_eq!(records[2]["events"][0]["result"], "connection_failure");
    }

    #[test]
    fn requires_matching_scope_and_respects_selection() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("version.mock.bl");
        let programs = [crate::parse(HEADER).unwrap()];
        for header in [
            r#"namespace shipping; version "2";"#,
            r#"namespace shop; version "1";"#,
        ] {
            fs::write(&file, header).unwrap();
            let error = compile(&programs, std::slice::from_ref(&file)).unwrap_err();
            assert!(error.message.contains("namespace or version"));
            assert_eq!(compile(&programs, &[]).unwrap(), "[]");
        }
    }

    #[test]
    fn reports_invalid_peers_matchers_and_events_at_the_fixture() {
        for invalid in [
            "mock unknown { when {} timeout; }",
            "mock start { when {} timeout; }",
            "mock quote { when {} timeout; }",
            "mock quote { when {value: true} timeout; }",
            "mock quote { when {weight: 1, weight: 1} timeout; }",
            "mock quote { when {weight: 0.00000000000000000000000000001e1} timeout; }",
            "mock quote { when {weight: \"SENTINEL\"} timeout; }",
            "mock quote { when {postcode: 1234} timeout; }",
            "mock quote { when {parcels: [{weight: 2, insured: true}]} timeout; }",
            "mock quote { when {parcels: [{weight: 2, insured: 1, note: null}]} timeout; }",
            "mock ping { when {} }",
            "mock ping { when {} delay \"1s\"; }",
            "mock ping { when {} delay \"abc\"; timeout; }",
            "mock ping { when {} delay \"1s\"; delay \"1s\"; timeout; }",
            "mock ping { when {} respond {status: 200, body: {}, raw: \"x\"} }",
            "mock ping { when {} respond {status: 600, body: false} }",
            "mock ping { when {} respond {status: 200, body: {a:1,a:2}} }",
            "mock ping { when {} respond {status: 200, raw: {}} }",
        ] {
            let err = compile_files(&[invalid]).unwrap_err();
            assert!(err.source_name.ends_with("0.mock.bl"), "{err}");
            assert!(
                err.span.is_some_and(|s| s.start >= HEADER.len()),
                "{invalid}"
            );
            assert!(!err.message.contains("SENTINEL"));
        }
    }
}
