use super::*;
pub(super) struct Analyse(pub(super) String);
impl Producer<Fixture> for Analyse {
    const NODE: &'static str = "analyse";
}
impl From<Analyse> for Value {
    fn from(result: Analyse) -> Self {
        Value::String(result.0)
    }
}

pub(super) fn graph() -> GraphDefinition<Fixture> {
    let call = Inference::<Fixture>::bind::<Analyse, String>(
        Contract {
            service: "analysis",
            namespace: "demo",
            version: "1",
            prompt: "Describe the message",
            schema: r#"{"type":"object","properties":{"result":{"type":"string"}},"required":["result"],"additionalProperties":false}"#,
            timeout: Duration::from_secs(60),
            reads_files: false,
            produces_files: false,
        },
        |input, _| {
            Ok(Bound {
                values: json!({"message":input["message"]}),
                files: vec![],
            })
        },
        |_| Ok(vec![]),
        |text, _| Ok(Analyse(text)),
        |code, _| Analyse(code.to_owned()),
    );
    let link = |source, target, label| GraphLink::<Fixture> {
        source,
        target,
        label,
        condition: None,
        fallback: false,
        value: if source == "analyse" {
            Some(Arc::new(|_, fields| Ok(fields["analyse"].clone())))
        } else {
            None
        },
    };
    GraphDefinition {
        namespace: "demo",
        version: "1",
        name: "check",
        decode_input: Box::new(Ok),
        retry: None,
        deadline: None,
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "analyse",
                kind: GraphNodeKind::Ai(call),
            },
            GraphNode {
                name: "done",
                kind: GraphNodeKind::End,
            },
        ],
        links: vec![
            link("start", "analyse", None),
            link("analyse", "done", None),
            link("analyse", "done", Some("ai_failure")),
            link("analyse", "done", Some("ai_refusal")),
            link("analyse", "done", Some("ai_uncertain")),
        ],
    }
}
