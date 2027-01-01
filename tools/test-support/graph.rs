//! Test scope for scheduler fixtures that deliberately use arbitrary JSON
//! payloads. Control operations still use the typed scheduler interface.
use blkit_core::compiled_graph::{End, GraphData, Item, Part};
use serde_json::Value;
use std::collections::HashMap;

pub struct Fixture;

impl GraphData for Fixture {
    type Value = Value;
    type Output<R> = Value;
    type Fields = HashMap<String, Value>;

    fn boundaries(process: &str) -> &'static [blkit_core::compiled_graph::Boundary<Self>] {
        use blkit_core::compiled_graph::{Boundary, Trigger};
        match process {
            "watch_quote" => &[Boundary {
                link: 4,
                name: "quoted",
                interrupting: true,
                trigger: Trigger::Condition {
                    watched: &[("quote", "fork")],
                    evaluate: |_, _, read| Ok(read("quote").map(|v| v["quote"] == "priced")),
                },
            }],
            "watch_call" => &[Boundary {
                link: 4,
                name: "stop",
                interrupting: true,
                trigger: Trigger::Condition {
                    watched: &[("signal", "fork")],
                    evaluate: |_, _, read| {
                        Ok(read("signal").and_then(|values| values["signal"].as_bool()))
                    },
                },
            }],
            "interrupt_call" => &[Boundary {
                link: 1,
                name: "expire",
                interrupting: true,
                trigger: Trigger::Timer(300),
            }],
            "pending_null" => &[Boundary {
                link: 2,
                name: "notify",
                interrupting: false,
                trigger: Trigger::Timer(100),
            }],
            "invalid_error" => &[Boundary {
                link: 2,
                name: "wrong_mode",
                interrupting: false,
                trigger: Trigger::Error(|_, _, _| Ok(true)),
            }],
            "boundary_test" => &[
                Boundary {
                    link: 2,
                    name: "first",
                    interrupting: true,
                    trigger: Trigger::Timer(150),
                },
                Boundary {
                    link: 3,
                    name: "second",
                    interrupting: true,
                    trigger: Trigger::Timer(150),
                },
            ],
            _ => &[],
        }
    }

    fn has_field(fields: &Self::Fields, node: &str, _: bool) -> bool {
        fields.contains_key(node)
    }

    fn restore_fields(_: &mut Self::Fields, _: &dyn Fn(&str, bool) -> bool) -> Result<(), String> {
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

    fn join(
        _: &str,
        kind: &str,
        branches: Vec<(Option<&str>, Part<Value>)>,
    ) -> Result<Value, String> {
        let mut branches = branches
            .into_iter()
            .map(|(label, Part(value))| (label, value));
        match kind {
            "and" => branches
                .map(|(label, value)| {
                    Ok((label.ok_or("AND branch needs label")?.to_owned(), value))
                })
                .collect::<Result<_, String>>()
                .map(Value::Object),
            "or" => Ok(Value::Array(branches.map(|(_, value)| value).collect())),
            "xor" => branches
                .next()
                .map(|(_, value)| value)
                .ok_or("missing XOR branch".into()),
            other => Err(format!("unknown join: {other}")),
        }
    }

    fn batch(_: &str, items: Vec<Item<Value>>) -> Result<Value, String> {
        Ok(Value::Array(items.into_iter().map(|item| item.0).collect()))
    }
    fn child_result(_: &str, End(value): End<Value>) -> Result<Value, String> {
        Ok(value)
    }
    fn result(End(value): End<&Value>) -> Result<Value, String> {
        Ok(value.clone())
    }
}

#[allow(dead_code)]
pub fn boundary_graph() -> blkit_core::compiled_graph::GraphDefinition<Fixture> {
    use blkit_core::compiled_graph::{
        GraphDefinition, GraphLink, GraphNode, GraphNodeKind, RequestSchema, RequestType,
    };
    use std::sync::Arc;
    GraphDefinition {
        namespace: "test",
        version: "1",
        name: "boundary_test",
        retry: None,
        deadline: None,
        decode_input: Box::new(Ok),
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "ask",
                kind: GraphNodeKind::InputRequest {
                    prompt: "Proceed?",
                    schema: RequestSchema {
                        ports: [("proceed".into(), RequestType::Named("Bool".into()))].into(),
                        records: Default::default(),
                        enums: Default::default(),
                    },
                    decode_response: Box::new(Ok),
                },
            },
            GraphNode {
                name: "done",
                kind: GraphNodeKind::End,
            },
        ],
        links: vec![
            GraphLink {
                source: "start",
                target: "ask",
                value: None,
                condition: None,
                fallback: false,
                label: None,
            },
            GraphLink {
                source: "ask",
                target: "done",
                value: Some(Arc::new(|_, v| Ok(v["ask"].clone()))),
                condition: None,
                fallback: false,
                label: None,
            },
            GraphLink {
                source: "ask",
                target: "done",
                value: Some(Arc::new(|_, _| Ok(Value::from("first")))),
                condition: None,
                fallback: false,
                label: None,
            },
            GraphLink {
                source: "ask",
                target: "done",
                value: Some(Arc::new(|_, _| Ok(Value::from("second")))),
                condition: None,
                fallback: false,
                label: None,
            },
        ],
    }
}

#[allow(dead_code)]
pub fn interrupt_call(
    mut graph: blkit_core::compiled_graph::GraphDefinition<Fixture>,
) -> blkit_core::compiled_graph::GraphDefinition<Fixture> {
    graph.name = "interrupt_call";
    graph.links.insert(
        1,
        blkit_core::compiled_graph::GraphLink {
            source: graph.links[1].source,
            target: "done",
            label: None,
            condition: None,
            fallback: false,
            value: Some(std::sync::Arc::new(|_, _| Ok(serde_json::json!("expired")))),
        },
    );
    graph
}
