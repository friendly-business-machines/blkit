use super::*;
use crate::graph::ai::{Task, attachment};
use std::path::Path;

impl Parser<'_> {
    pub(super) fn inference_mock(
        &mut self,
        program: &Program,
        task: &Task,
        source: &Path,
        root: Option<&Path>,
    ) -> ResultOf<Value> {
        let (_, result_type) = task
            .business_output()
            .map_err(|e| CompilerError::located(e, self.span()))?;
        self.expect("{")?;
        self.expect("when")?;
        let mut fields = serde_json::Map::new();
        self.expect("{")?;
        if !self.eat("}") {
            loop {
                let span = self.span();
                let key = self.take(Token::Identifier)?;
                let Some((_, ty)) = task.inputs.iter().find(|(k, _)| k == key) else {
                    return Err(CompilerError::located("unknown ai_task input", span));
                };
                self.expect(":")?;
                let literal = if attachment(ty) {
                    self.expect("file")?;
                    self.expect("(")?;
                    let bytes = crate::fixtures::file_contents(
                        root,
                        source,
                        &self.string()?,
                        span.clone(),
                    )?;
                    self.expect(")")?;
                    let mut encoded = String::with_capacity(bytes.len() * 2);
                    for byte in bytes {
                        use std::fmt::Write;
                        let _ = write!(encoded, "{byte:02x}");
                    }
                    Value::String(encoded)
                } else {
                    let value = self.literal(0)?;
                    if crate::testing::wire_literal(program, ty, &value).is_none() {
                        return Err(CompilerError::located(
                            format!("expected {ty} for {key}"),
                            span,
                        ));
                    }
                    value
                };
                if fields.insert(key.into(), literal).is_some() {
                    return Err(CompilerError::located("duplicate fixture field", span));
                }
                if self.eat("}") {
                    break;
                }
                self.expect(",")?;
            }
        }
        if fields.is_empty() && !task.inputs.is_empty() {
            return Err(CompilerError::located(
                "expected an AI input matcher",
                self.span(),
            ));
        }
        let mut events = Vec::new();
        while events.is_empty() || !self.eat("}") {
            let span = self.span();
            let delay_ms = if self.eat("delay") {
                let delay = duration(self.take(Token::String)?)
                    .map_err(|_| CompilerError::located("invalid mock delay", span.clone()))?;
                self.expect(";")?;
                delay.as_millis() as u64
            } else {
                0
            };
            let outcome = match self.take(Token::Identifier)? {
                action @ ("failure" | "timeout" | "refusal" | "uncertain") => {
                    self.expect(";")?;
                    json!(action)
                }
                "respond" => {
                    let mut answer = self.object(0, |_, _, _| Ok(()))?;
                    let invalid = || {
                        CompilerError::located(
                            "expected a single typed result or a raw response string",
                            span.clone(),
                        )
                    };
                    let body = match (answer.remove("result"), answer.remove("raw")) {
                        (Some(value), None) if answer.is_empty() => {
                            let result = crate::testing::wire_literal(program, result_type, &value)
                                .ok_or_else(invalid)?;
                            json!({"result":result}).to_string()
                        }
                        (None, Some(Value::String(raw))) if answer.is_empty() => raw,
                        _ => return Err(invalid()),
                    };
                    json!({"respond":body})
                }
                _ => {
                    return Err(CompilerError::located(
                        "expected respond, failure, timeout, refusal or uncertain",
                        span,
                    ));
                }
            };
            events.push(json!({"delay_ms":delay_ms,"result":{"inference":outcome}}));
        }
        Ok(json!({"when":fields,"events":events,"ai":true}))
    }
}

// Two partial matches overlap if every field they have in common can be equal.
pub(super) fn overlaps(previous: &Value, next: &Value) -> bool {
    previous["ai"] == true
        && previous["peer"] == next["peer"]
        && previous["when"].as_object().is_some_and(|fields| {
            fields.iter().all(|(key, value)| {
                next["when"]
                    .get(key)
                    .is_none_or(|other| compatible(value, other))
            })
        })
}
fn compatible(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            crate::fixtures::decimal(&x.to_string()) == crate::fixtures::decimal(&y.to_string())
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| compatible(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|w| compatible(v, w)))
        }
        _ => a == b,
    }
}
