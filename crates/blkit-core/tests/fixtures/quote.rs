use super::*;
pub(super) const CARRIER: Service = Service {
    name: "carrier",
    bearer: false,
};

impl blkit_core::compiled_graph::Producer<Fixture> for Value {
    const NODE: &'static str = "quote";
}

pub(super) fn graph() -> GraphDefinition<Fixture> {
    let call = Http::<Fixture>::bind::<Value>(
        CARRIER,
        |input, _, mock| {
            Ok(Request {
                service: CARRIER,
                path: "/quotes",
                query: String::new(),
                body: Some(serde_json::to_vec(input).unwrap()),
                provider: false,
                timeout: Duration::from_secs(5),
                retry: None,
                namespace: "shipping",
                version: "1",
                peer: "quote",
                inputs: if mock { input.clone() } else { Value::Null },
            })
        },
        |bytes| blkit_core::outbound::decode::<String>(bytes).map(Value::String),
        |reason, status| json!({"reason":reason,"status":status}),
    );
    let link = |source, target, label| GraphLink::<Fixture> {
        source,
        target,
        label,
        condition: None,
        fallback: false,
        value: if source == "quote" {
            Some(Arc::new(|_, fields| Ok(fields["quote"].clone())))
        } else {
            None
        },
    };
    GraphDefinition {
        namespace: "shipping",
        version: "1",
        name: "parcel",
        decode_input: Box::new(Ok),
        retry: None,
        deadline: None,
        nodes: vec![
            GraphNode {
                name: "start",
                kind: GraphNodeKind::Start,
            },
            GraphNode {
                name: "quote",
                kind: GraphNodeKind::Http(call),
            },
            GraphNode {
                name: "done",
                kind: GraphNodeKind::End,
            },
            GraphNode {
                name: "rejected",
                kind: GraphNodeKind::End,
            },
            GraphNode {
                name: "reconcile",
                kind: GraphNodeKind::End,
            },
        ],
        links: vec![
            link("start", "quote", None),
            link("quote", "done", None),
            link("quote", "rejected", Some("http_failure")),
            link("quote", "reconcile", Some("uncertain")),
        ],
    }
}
