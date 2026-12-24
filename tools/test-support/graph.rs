//! Test scope for scheduler fixtures that deliberately use arbitrary JSON
//! payloads. Control operations still use the typed scheduler interface.
use blkit_core::compiled_graph::GraphData;
use serde_json::Value;
use std::collections::HashMap;

pub struct Fixture;

impl GraphData for Fixture {
    type Value = Value;
    type Fields = HashMap<String, Value>;

    fn restore_fields(_: &mut Self::Fields) -> Result<(), String> {
        Ok(())
    }

    fn restore_value(
        _: blkit_core::compiled_graph::Payload<'_>,
        _: &mut Value,
    ) -> Result<(), String> {
        Ok(())
    }

    fn put(fields: &mut Self::Fields, node: &str, value: Value) -> Result<(), String> {
        fields.insert(node.to_owned(), value);
        Ok(())
    }

    fn clear(fields: &mut Self::Fields, node: &str) {
        fields.remove(node);
    }

    fn intersect(fields: &mut Self::Fields, other: &Self::Fields) {
        fields.retain(|key, value| other.get(key) == Some(value));
    }

    fn join(_: &str, kind: &str, branches: Vec<(Option<&str>, Value)>) -> Result<Value, String> {
        match kind {
            "and" => branches
                .into_iter()
                .map(|(label, value)| {
                    Ok((label.ok_or("AND branch needs label")?.to_owned(), value))
                })
                .collect::<Result<_, String>>()
                .map(Value::Object),
            "or" => Ok(Value::Array(
                branches.into_iter().map(|(_, value)| value).collect(),
            )),
            "xor" => branches
                .into_iter()
                .next()
                .map(|(_, value)| value)
                .ok_or("missing XOR branch".into()),
            other => Err(format!("unknown join: {other}")),
        }
    }

    fn batch(_: &str, items: Vec<Value>) -> Result<Value, String> {
        Ok(Value::Array(items))
    }
    fn child_result(_: &str, value: Value) -> Result<Value, String> {
        Ok(value)
    }
    fn result(value: &Value) -> Result<Value, String> {
        Ok(value.clone())
    }
}
