use super::*;
mod boundary;

fn request_type(ty: &Type, program: &Program) -> String {
    match ty {
        Type::Named(name) => {
            format!("::blkit_core::compiled_graph::RequestType::Named({name:?}.into())")
        }
        Type::Generic(kind, inner) if kind == "Table" => {
            let Type::Named(name) = inner.as_ref() else {
                unreachable!("validated table row type")
            };
            let row = program
                .records
                .iter()
                .find(|record| record.name == *name)
                .expect("validated table row schema");
            let fields = row
                .fields
                .iter()
                .map(|(field, ty)| format!("({field:?}.into(), {})", request_type(ty, program)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("::blkit_core::compiled_graph::RequestType::Table(vec![{fields}])")
        }
        Type::Generic(kind, inner) => format!(
            "::blkit_core::compiled_graph::RequestType::{kind}(::std::boxed::Box::new({}))",
            request_type(inner, program)
        ),
    }
}

pub(super) fn request_schema(outputs: &[(String, Type)], program: &Program) -> String {
    let ports = outputs
        .iter()
        .map(|(name, ty)| format!("({name:?}.into(), {})", request_type(ty, program)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut records = std::collections::BTreeMap::new();
    let mut enums = std::collections::BTreeMap::new();
    let mut pending: Vec<&Type> = outputs.iter().map(|(_, ty)| ty).collect();
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Generic(_, inner) => pending.push(inner),
            Type::Named(name) => {
                if let Some(record) = program.records.iter().find(|item| item.name == *name) {
                    if !records.contains_key(name) {
                        let fields = record
                            .fields
                            .iter()
                            .map(|(field, ty)| {
                                format!("({field:?}.into(), {})", request_type(ty, program))
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        records.insert(name, format!("({name:?}.into(), [{fields}].into())"));
                        pending.extend(record.fields.iter().map(|(_, ty)| ty));
                    }
                } else if let Some(item) = program.enums.iter().find(|item| item.name == *name) {
                    let variants = item
                        .variants
                        .iter()
                        .map(|variant| format!("{variant:?}.into()"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    enums.insert(name, format!("({name:?}.into(), vec![{variants}])"));
                }
            }
        }
    }
    format!(
        "::blkit_core::compiled_graph::RequestSchema {{ ports: [{ports}].into(), records: [{}].into(), enums: [{}].into() }}",
        records.values().cloned().collect::<Vec<_>>().join(", "),
        enums.values().cloned().collect::<Vec<_>>().join(", ")
    )
}

pub(super) fn retry_expression(policy: Option<&crate::RetryPolicy>) -> String {
    policy.map_or("::std::option::Option::None".into(), |policy| format!("::std::option::Option::Some(::blkit_core::RetryPolicy {{ max_retries: {}, retry_for: ::std::time::Duration::from_millis({}), retry_delay: ::std::time::Duration::from_millis({}), backoff: {:?} }})", policy.max_retries, policy.retry_for.as_millis(), policy.retry_delay.as_millis(), policy.backoff))
}

fn emit_source_graph(
    process: &crate::compiler::Process,
    program: &Program,
    out: &mut String,
) -> Result<(), String> {
    let graph = process.source_graph.as_ref().unwrap();
    let process_name = &process.name;
    let start = program
        .peer_nodes
        .iter()
        .find(|peer| {
            matches!(peer.kind, PeerKind::Start { .. })
                && graph.flows.iter().any(|(source, _)| source == &peer.name)
        })
        .ok_or("missing start event")?;
    let PeerKind::Start { outputs } = &start.kind else {
        unreachable!()
    };
    let retry = retry_expression(process.retry.as_ref());
    let deadline = process.deadline.as_ref().map_or("::std::option::Option::None".into(), |policy| format!("::std::option::Option::Some(::blkit_core::DeadlinePolicy {{ origin: {:?}, duration: ::std::time::Duration::from_millis({}) }})", policy.origin, policy.duration.as_millis()));
    let decode = decode_ports(
        outputs,
        program,
        &format!("__BlStart_{}", start.name),
        &format!("Start_{}", start.name),
        true,
    );
    out.push_str(&format!("::blkit_core::compiled_graph::CompiledGraph::new(::blkit_core::compiled_graph::GraphDefinition::<__BlData> {{ namespace: NAMESPACE, version: VERSION, name: {process_name:?}, retry: {retry}, deadline: {deadline}, decode_input: ::std::boxed::Box::new(|value| {{ {decode} }}), nodes: vec![\n"));
    let mut emitted = std::collections::HashSet::new();
    for name in std::iter::once(&start.name).chain(graph.flows.iter().map(|(_, target)| target)) {
        if !emitted.insert(name.as_str()) {
            continue;
        }
        let kind = if name == &start.name {
            "::blkit_core::compiled_graph::GraphNodeKind::Start".to_owned()
        } else if let Some(peer) = program.peer_nodes.iter().find(|peer| peer.name == *name) {
            match &peer.kind {
                PeerKind::End { .. } => "::blkit_core::compiled_graph::GraphNodeKind::End".into(),
                PeerKind::Split { kind } => {
                    format!("::blkit_core::compiled_graph::GraphNodeKind::Split({kind:?})")
                }
                PeerKind::Join { kind, split, .. } => format!(
                    "::blkit_core::compiled_graph::GraphNodeKind::Join {{ kind: {kind:?}, split: {split:?} }}"
                ),
                // A side end has no result evaluator and closes only its firing.
                PeerKind::Terminal {
                    kind: "BoundaryEnd",
                } => "::blkit_core::compiled_graph::GraphNodeKind::End".into(),
                PeerKind::Terminal { kind } => {
                    format!("::blkit_core::compiled_graph::GraphNodeKind::{kind}")
                }
                PeerKind::PauseFor(duration) => format!(
                    "::blkit_core::compiled_graph::GraphNodeKind::PauseFor(::std::time::Duration::from_millis({}))",
                    duration.as_millis()
                ),
                PeerKind::PauseUntil { input } => format!(
                    "::blkit_core::compiled_graph::GraphNodeKind::PauseUntil(::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| ({}).timestamp_millis()))",
                    bound_value(graph, name, input, program)?
                ),
                PeerKind::Subprocess {
                    process: child,
                    inputs,
                    ..
                } => {
                    let start = child_start(child, program)?;
                    let fields = bound_fields(graph, name, inputs, program)?;
                    let check = check_record_fields(inputs, program, "true");
                    let mutable = if check.is_empty() { "" } else { "mut " };
                    format!(
                        "::blkit_core::compiled_graph::GraphNodeKind::Subprocess {{ process: {child:?}, input: ::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| {{ let {mutable}value = __BlStart_{start} {{ {fields} }}; {check} ::std::result::Result::Ok(__BlPort::new(__BlValue::Start_{start}(value))) }}) }}"
                    )
                }
                PeerKind::InputRequest { prompt, outputs } => {
                    let decode = decode_ports(
                        outputs,
                        program,
                        &format!("__BlReply_{name}"),
                        &format!("Node_{name}"),
                        false,
                    );
                    let schema = request_schema(outputs, program);
                    format!(
                        "::blkit_core::compiled_graph::GraphNodeKind::InputRequest {{ prompt: {prompt:?}, schema: {schema}, decode_response: ::std::boxed::Box::new(|value| {{ (|| -> ::std::result::Result<__BlValue,String> {{ {decode} }})().map(__BlPort::new) }}) }}"
                    )
                }
                PeerKind::Ai(task) => ai::node(
                    name,
                    task,
                    program,
                    task.inputs
                        .iter()
                        .map(|(port, _)| bound_value(graph, name, port, program))
                        .collect::<Result<_, _>>()?,
                ),
                PeerKind::Http(request) => http::node(
                    name,
                    request,
                    program,
                    request
                        .inputs
                        .iter()
                        .map(|(port, _)| bound_value(graph, name, port, program))
                        .collect::<Result<_, _>>()?,
                ),
                PeerKind::Start { .. } => return Err("multiple start events".into()),
            }
        } else {
            let decision = program
                .decisions
                .iter()
                .find(|task| task.name == *name)
                .ok_or_else(|| format!("unknown decision task: {name}"))?;
            let producer =
                format!("<__BlTask_{name} as ::blkit_core::compiled_graph::Producer<__BlData>>");
            if let Some(multi) = graph
                .multi_instances
                .iter()
                .find(|multi| multi.node == *name)
            {
                let list = Type::Generic("List".into(), Box::new(decision.inputs[0].1.clone()));
                let items = route_closure(&multi.items, graph, program, &list, |expr| {
                    format!("({expr}).into_iter().map(__BlValue::Item_{name}).collect()")
                })?;
                format!(
                    "::blkit_core::compiled_graph::GraphNodeKind::MultiInstance {{ task: {producer}::bind(::std::sync::Arc::new(|item, _| {{ let __BlValue::Item_{name}(value)=item else {{return ::std::result::Result::Err(\"invalid batch item for {name}\".into())}}; ::std::result::Result::Ok(__BlTask_{name}(self::{name}(value.clone())?)) }})), items: {items}, parallel: {} }}",
                    multi.parallel
                )
            } else {
                let mut args = Vec::new();
                let mut bindings = String::new();
                for (index, (port, ty)) in decision.inputs.iter().enumerate() {
                    let value = bound_value(graph, name, port, program)?;
                    let variable = format!("input_{index}");
                    bindings.push_str(&format!("let {variable}: {} = {value};", rust_type(ty)));
                    args.push(variable);
                }
                let call = format!(
                    "{producer}::bind(::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| {{ {bindings} ::std::result::Result::Ok(__BlTask_{name}(self::{}({})?)) }}))",
                    decision.name,
                    args.join(", ")
                );
                if let Some(repeat) = graph.repetitions.iter().find(|repeat| repeat.node == *name) {
                    let condition = route_closure(
                        &repeat.condition,
                        graph,
                        program,
                        &Type::Named("Bool".into()),
                        |expr| expr,
                    )?;
                    let initial = repeat
                        .initial
                        .as_ref()
                        .map(|expr| {
                            route_closure(expr, graph, program, &decision.outputs[0].1, |expr| {
                                format!("__BlPort::new(__BlValue::Node_{name}({expr}))")
                            })
                            .map(|closure| format!("::std::option::Option::Some({closure})"))
                        })
                        .transpose()?
                        .unwrap_or_else(|| "::std::option::Option::None".into());
                    let max_iterations = repeat
                        .max_iterations
                        .map_or("::std::option::Option::None".into(), |limit| {
                            format!("::std::option::Option::Some({limit})")
                        });
                    let max_duration = repeat.max_duration.map_or("::std::option::Option::None".into(), |limit| {
                        format!(
                            "::std::option::Option::Some(::std::time::Duration::from_millis({}))",
                            limit.as_millis()
                        )
                    });
                    format!(
                        "::blkit_core::compiled_graph::GraphNodeKind::TaskLoop({call}, ::blkit_core::compiled_graph::LoopPolicy {{ condition: {condition}, initial: {initial}, before: {}, max_iterations: {max_iterations}, max_duration: {max_duration} }})",
                        repeat.before
                    )
                } else {
                    format!("::blkit_core::compiled_graph::GraphNodeKind::Task({call})")
                }
            }
        };
        out.push_str(&format!(
            "::blkit_core::compiled_graph::GraphNode {{ name: {name:?}, kind: {kind} }},\n"
        ));
    }
    out.push_str("], links: vec![\n");
    for (index, (source, target)) in graph.flows.iter().enumerate() {
        let value = if let Some(peer) = program.peer_nodes.iter().find(|peer| peer.name == *target)
        {
            if let PeerKind::End { inputs } = &peer.kind {
                let expression = if inputs.len() == 1 {
                    bound_value(graph, target, &inputs[0].0, program)?
                } else {
                    let fields = bound_fields(graph, target, inputs, program)?;
                    format!("__BlEnd_{process_name} {{ {fields} }}")
                };
                format!(
                    "::std::option::Option::Some(::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| {{ ::std::result::Result::Ok(__BlPort::end(__BlPort::new(__BlValue::End_{process_name}({expression})))) }}))"
                )
            } else if let PeerKind::Join { inputs, .. } = &peer.kind {
                let binding = graph
                    .bindings
                    .iter()
                    .find(|bind| bind.target == *target && bind.source == *source)
                    .ok_or_else(|| {
                        format!("join {target} missing incoming binding from {source}")
                    })?;
                let expression =
                    bound_value_from(graph, target, &binding.input, Some(source), program)?;
                let index = inputs
                    .iter()
                    .position(|(name, _)| name == &binding.input)
                    .ok_or("unknown join input")?;
                format!(
                    "::std::option::Option::Some(::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| {{ ::std::result::Result::Ok(__BlPort::branch(__BlPort::new(__BlValue::Part_{index}_{target}({expression})))) }}))"
                )
            } else {
                "::std::option::Option::None".into()
            }
        } else {
            "::std::option::Option::None".into()
        };
        let route = graph.routes.iter().find(|route| route.flow_index == index);
        let condition = route
            .and_then(|route| route.condition.as_ref())
            .map(|predicate| {
                route_closure(
                    predicate,
                    graph,
                    program,
                    &Type::Named("Bool".into()),
                    |expr| expr,
                )
                .map(|closure| format!("::std::option::Option::Some({closure})"))
            })
            .transpose()?
            .unwrap_or_else(|| "::std::option::Option::None".into());
        let fallback = route.is_some_and(|route| route.fallback);
        let label = route.and_then(|route| route.outcome.as_deref().or(route.label.as_deref()));
        out.push_str(&format!("::blkit_core::compiled_graph::GraphLink {{ source: {source:?}, target: {target:?}, value: {value}, condition: {condition}, fallback: {fallback}, label: {label:?} }},\n"));
    }
    out.push_str("] }),\n");
    Ok(())
}

use crate::graph::SourceGraph;
use std::fmt::Write;

pub(super) fn emit_record(out: &mut String, name: &str, ports: &[(String, Type)]) {
    writeln!(out,"#[allow(non_camel_case_types,non_snake_case)] #[derive(Debug,Clone,PartialEq,::serde::Serialize,::serde::Deserialize)] #[serde(deny_unknown_fields)] pub struct {name} {{").unwrap();
    for (field, ty) in ports {
        if matches!(ty,Type::Generic(kind,_) if kind=="Nullable") {
            out.push_str("#[serde(deserialize_with = \"__bl_required_nullable\")] ");
        }
        writeln!(out, "pub {field}: {},", rust_type(ty)).unwrap();
    }
    out.push_str("}\n");
}

fn decode_ports(
    ports: &[(String, Type)],
    program: &Program,
    record: &str,
    variant: &str,
    start: bool,
) -> String {
    let boundary = if start {
        "start input"
    } else {
        "request response"
    };
    let mut body = format!(
        "let object=value.as_object().ok_or(\"{boundary} must be an object\")?; if object.len()!={} {{ return ::std::result::Result::Err(\"invalid {boundary} ports\".into()); }} ::std::result::Result::Ok(__BlValue::{variant}({record} {{",
        ports.len()
    );
    for (port, ty) in ports {
        let check = decision::decode_input("typed", ty, program, start);
        write!(body,"{port}: {{let typed: {} = ::serde_json::from_value(object.get({port:?}).ok_or(\"missing {boundary} port: {port}\")?.clone()).map_err(|e|e.to_string())?; {check} typed}},",rust_type(ty)).unwrap();
    }
    body.push_str("}))");
    body
}

fn child_start<'a>(child: &str, program: &'a Program) -> Result<&'a str, String> {
    let graph = program
        .processes
        .iter()
        .find(|p| p.name == child)
        .and_then(|p| p.source_graph.as_ref())
        .ok_or("missing child graph")?;
    program
        .peer_nodes
        .iter()
        .find(|peer| {
            matches!(peer.kind, PeerKind::Start { .. })
                && graph.flows.iter().any(|(from, _)| *from == peer.name)
        })
        .map(|peer| peer.name.as_str())
        .ok_or_else(|| "missing child start".into())
}

fn read_port(graph: &SourceGraph, program: &Program, node: &str, port: &str) -> String {
    let peer = program.peer_nodes.iter().find(|peer| peer.name == node);
    if matches!(peer.map(|p| &p.kind), Some(PeerKind::Start { .. })) {
        return format!(
            "(match source {{ __BlValue::Start_{node}(input)=>::std::option::Option::Some(input.{port}.clone()), _=>::std::option::Option::None }})"
        );
    }
    let record = match peer.map(|p| &p.kind) {
        Some(PeerKind::Ai(task)) => return ai::read(node, port, task),
        Some(PeerKind::Http(_)) => return http::read(node, port),
        Some(PeerKind::InputRequest { .. }) => true,
        Some(PeerKind::Subprocess { outputs, .. }) => outputs.len() != 1,
        _ => program
            .decisions
            .iter()
            .any(|model| model.name == node && model.outputs.len() > 1),
    };
    let prefix = if graph.multi_instances.iter().any(|m| m.node == node) {
        "Batch"
    } else {
        "Node"
    };
    let field = if record {
        format!(".{port}")
    } else {
        String::new()
    };
    format!("values.{prefix}_{node}.as_ref().map(|slot|slot.0{field}.clone())")
}

fn bound_value(
    graph: &SourceGraph,
    target: &str,
    port: &str,
    program: &Program,
) -> Result<String, String> {
    bound_value_from(graph, target, port, None, program)
}

fn bound_value_from(
    graph: &SourceGraph,
    target: &str,
    port: &str,
    source: Option<&str>,
    program: &Program,
) -> Result<String, String> {
    let reads = graph
        .bindings
        .iter()
        .filter(|b| b.target == target && b.input == port && source.is_none_or(|s| s == b.source))
        .map(|b| match b.attachment_index() {
            None=>read_port(graph,program,&b.source,&b.output),
            Some(index)=>{
                let node=&b.source;
                if program.peer_nodes.iter().any(|p|p.name==*node && matches!(p.kind,PeerKind::Start{..})){
                    format!("::std::option::Option::Some(::blkit_core::inference::Selection::Start({index}))")
                }else{
                    format!("values.request_{node}.map(|activation|::blkit_core::inference::Selection::Reply{{peer:{node:?},index:{index},activation}})")
                }
            }
        })
        .collect::<Vec<_>>();
    let selected = match reads.as_slice() {
        [] => return Err(format!("missing binding: {target}.{port}")),
        [read] => read.clone(),
        _ => format!(
            "{{let mut candidates=[{}].into_iter().flatten(); let selected=candidates.next(); if candidates.next().is_some() {{return ::std::result::Result::Err(\"ambiguous bound value at {target}.{port}\".into());}} selected}}",
            reads.join(",")
        ),
    };
    Ok(format!(
        "{selected}.ok_or(\"bound value unavailable at {target}.{port}\")?"
    ))
}

fn bound_fields(
    graph: &SourceGraph,
    target: &str,
    ports: &[(String, Type)],
    program: &Program,
) -> Result<String, String> {
    let mut fields = String::new();
    for (port, _) in ports {
        write!(
            fields,
            "{port}: {},",
            bound_value(graph, target, port, program)?
        )
        .unwrap();
    }
    Ok(fields)
}

fn route_closure(
    expression: &Expr,
    graph: &SourceGraph,
    program: &Program,
    expected: &Type,
    wrap: impl FnOnce(String) -> String,
) -> Result<String, String> {
    let (expression, refs) = crate::graph::route_expression(expression, graph, program)?;
    let mut vars = String::new();
    let mut env = HashMap::new();
    for (index, (node, port, ty)) in refs.iter().enumerate() {
        let read = read_port(graph, program, node, port);
        let name = format!("__bl_route_{index}");
        write!(
            vars,
            "let {name}: {} = {read}.ok_or(\"route source unavailable: {node}.{port}\")?;",
            rust_type(ty)
        )
        .unwrap();
        env.insert(name, ty.clone());
    }
    let result = wrap(emit_typed_expr(
        &expression,
        program,
        &[],
        &env,
        Some(expected),
    ));
    Ok(format!(
        "::std::sync::Arc::new(|source: &__BlValue, values: &__BlFields| {{ {vars} ::std::result::Result::Ok({result}) }})"
    ))
}

/// A scope can contain multiple processes. Only the scheduler sees the
/// tagged work results. Bindings read concrete fields from the active route.
#[derive(Default)]
struct Scope {
    variants: String,
    fields: String,
    has_field: String,
    restore_fields: String,
    restore_values: String,
    put: String,
    mark_reply: String,
    clear: String,
    intersect: String,
    joins: String,
    batches: String,
    children: String,
    ends: String,
}

// A port group with a single output normally uses the value itself.
// Requests and start events always have a record, including single ports.
fn restore_ports(ports: &[(String, Type)], record: bool, program: &Program) -> String {
    if !record && let [(_, ty)] = ports {
        return decision::decode_input_value("value", ty, program, "false");
    }
    check_record_fields(ports, program, "false")
}

fn check_record_fields(ports: &[(String, Type)], program: &Program, reject_nulls: &str) -> String {
    let mut checks = String::new();
    for (name, ty) in ports {
        let body = decision::decode_input_value("field", ty, program, reject_nulls);
        if !body.is_empty() {
            write!(checks, "{{let field = &mut value.{name}; {body} }}").unwrap();
        }
    }
    checks
}

impl Scope {
    fn payload(&mut self, role: &str, node: &str, variant: &str, check: &str) {
        writeln!(
            self.restore_values,
            "(::blkit_core::compiled_graph::Payload::{role}({node:?}),__BlValue::{variant}(value))=>{{ {check} }},"
        )
        .unwrap();
    }
    fn slot(&mut self, node: &str, prefix: &str, ty: &str, check: &str) {
        let key = format!("{prefix}_{node}");
        writeln!(self.variants, "{key}({ty}),").unwrap();
        if prefix == "Node" {
            self.payload("Output", node, &key, check);
        }
        let aggregate = prefix == "Batch";
        writeln!(
            self.has_field,
            "({node:?},{aggregate})=>fields.{key}.is_some(),"
        )
        .unwrap();
        writeln!(self.restore_fields,"if fields.{key}.is_some() && !valid({node:?},{aggregate}) {{ return ::std::result::Result::Err(\"unexpected field {key}\".into()); }}").unwrap();
        if !check.is_empty() {
            let check = if prefix == "Batch" {
                format!("for value in value {{ {check} }}")
            } else {
                check.to_owned()
            };
            writeln!(self.restore_fields,"if let ::std::option::Option::Some((value,))=&mut fields.{key} {{ (|| -> ::std::result::Result<(),String> {{ {check} ::std::result::Result::Ok(()) }})().map_err(|e|format!(\"{node}: {{e}}\"))?; }}").unwrap();
        }
        // A one-element tuple keeps a present Nullable<T> distinct from a missing slot.
        writeln!(
            self.fields,
            "#[serde(skip_serializing_if=\"::std::option::Option::is_none\")] {key}: ::std::option::Option<({ty},)>,"
        )
        .unwrap();
        writeln!(
            self.put,
            "({node:?},__BlValue::{key}(v))=>fields.{key}=::std::option::Option::Some((v,)),"
        )
        .unwrap();
        writeln!(
            self.clear,
            "if node=={node:?} {{ fields.{key}=::std::option::Option::None; }}"
        )
        .unwrap();
        writeln!(
            self.intersect,
            "if fields.{key}!=other.{key} {{fields.{key}=::std::option::Option::None;}}"
        )
        .unwrap();
    }

    fn join(
        &mut self,
        name: &str,
        kind: &str,
        inputs: &[(String, Type)],
        ty: &Type,
        program: &Program,
    ) {
        self.slot(
            name,
            "Node",
            &rust_type(ty),
            &decision::decode_input_value("value", ty, program, "false"),
        );
        for (index, (port, input)) in inputs.iter().enumerate() {
            let label = if kind == "and" {
                format!("::std::option::Option::Some({port:?})")
            } else {
                "_".into()
            };
            let check = decision::decode_input_value("value", input, program, "false");
            writeln!(self.restore_values,
                "(::blkit_core::compiled_graph::Payload::Branch({name:?},{label}),__BlValue::Part_{index}_{name}(value))=>{{ {check} }},"
            ).unwrap();
            writeln!(self.variants, "Part_{index}_{name}({}),", rust_type(input)).unwrap();
        }
        let result = match kind {
            "and" => {
                let Type::Named(record) = ty else {
                    unreachable!("validated AND output")
                };
                let mut init = String::new();
                let mut arms = String::new();
                let mut fields = String::new();
                for (index, (port, _)) in inputs.iter().enumerate() {
                    let field = rust_record_field(program, record, port);
                    write!(init, "let mut part_{index}=::std::option::Option::None;").unwrap();
                    write!(
                        arms,
                        "(::std::option::Option::Some({port:?}),__BlValue::Part_{index}_{name}(v))=>part_{index}=::std::option::Option::Some(v),"
                    )
                    .unwrap();
                    write!(
                        fields,
                        "{field}:part_{index}.ok_or(\"missing join port {name}.{port}\")?,"
                    )
                    .unwrap();
                }
                format!(
                    "{{{init} for part in branches {{match part {{{arms} _=>return ::std::result::Result::Err(\"invalid AND input\".into())}}}} {record} {{{fields}}}}}"
                )
            }
            "or" => format!(
                "branches.map(|(_,part)| match part {{__BlValue::Part_0_{name}(value)=>::std::result::Result::Ok(value),_=>::std::result::Result::Err(\"invalid OR input\".to_string())}}).collect::<::std::result::Result<Vec<_>,String>>()?"
            ),
            "xor" => format!(
                "match branches.next() {{::std::option::Option::Some((_,__BlValue::Part_0_{name}(v)))=>v,_=>return ::std::result::Result::Err(\"invalid XOR input\".into())}}"
            ),
            _ => unreachable!("validated join"),
        };
        writeln!(
            self.joins,
            "({name:?},{kind:?})=>::std::result::Result::Ok(__BlValue::Node_{name}({result})),"
        )
        .unwrap();
    }

    fn emit(self, out: &mut String, boundaries: &str) {
        let Self {
            variants,
            fields,
            has_field,
            restore_fields,
            restore_values,
            put,
            mark_reply,
            clear,
            intersect,
            joins,
            batches,
            children,
            ends,
        } = self;
        writeln!(
            out,
            r#"
#[derive(Debug,Clone,PartialEq,::serde::Serialize,::serde::Deserialize)]
#[allow(non_camel_case_types)]
pub enum __BlValue {{ {variants} }}
#[derive(Debug,Default,Clone,::serde::Serialize,::serde::Deserialize)]
#[allow(non_snake_case)]
#[serde(deny_unknown_fields)]
pub struct __BlFields {{ {fields} }}
pub struct __BlData;
pub struct __BlPort<R>(__BlValue, ::std::marker::PhantomData<fn() -> R>);
impl<R> __BlPort<R> {{
    fn new(value: __BlValue) -> Self {{ Self(value, ::std::marker::PhantomData) }}
}}
impl<R> ::std::convert::From<__BlPort<R>> for __BlValue {{
    fn from(value: __BlPort<R>) -> Self {{ value.0 }}
}}
#[allow(dead_code)]
impl __BlPort<::blkit_core::compiled_graph::Edge> {{
    fn branch(value: __BlPort<::blkit_core::compiled_graph::Branch>) -> Self {{ Self::new(value.0) }}
    fn end(value: __BlPort<::blkit_core::compiled_graph::Terminal>) -> Self {{ Self::new(value.0) }}
}}
#[allow(unused_variables,unreachable_code,unreachable_patterns)]
impl ::blkit_core::compiled_graph::GraphData for __BlData {{
    type Value = __BlValue;
    type Output<R> = __BlPort<R>;
    type Fields = __BlFields;
    {boundaries}
    fn mark_reply(fields:&mut __BlFields,node:&::std::primitive::str,id: ::std::primitive::u64){{ {mark_reply} }}
    fn has_field(fields:&__BlFields,node:&::std::primitive::str,batch: ::std::primitive::bool)->::std::primitive::bool{{
        match (node,batch) {{ {has_field} _=>false }}
    }}
    fn restore_fields(fields:&mut __BlFields, valid:&dyn ::std::ops::Fn(&::std::primitive::str,::std::primitive::bool)->::std::primitive::bool)->::std::result::Result<(),String>{{
        {restore_fields}
        ::std::result::Result::Ok(())
    }}
    fn restore_value(expected: ::blkit_core::compiled_graph::Payload<'_>,value:&mut __BlValue)->::std::result::Result<(),String>{{
        match (expected,value) {{
            {restore_values}
            (role,_)=>return ::std::result::Result::Err(format!("unexpected payload for {{role:?}}")),
        }}
        ::std::result::Result::Ok(())
    }}
    fn put(fields:&mut __BlFields,node:&::std::primitive::str,value:__BlValue)->::std::result::Result<(),String>{{
        match (node,value) {{ {put} _=>return ::std::result::Result::Err(format!("unexpected result for {{node}}")) }}
        ::std::result::Result::Ok(())
    }}
    fn clear(fields:&mut __BlFields,node:&::std::primitive::str){{ {clear} }}
    fn intersect(fields:&mut __BlFields,other:&__BlFields){{ {intersect} }}
    fn join(node:&::std::primitive::str,kind:&::std::primitive::str,branches:Vec<(::std::option::Option<&::std::primitive::str>,::blkit_core::compiled_graph::Part<__BlValue>)>)->::std::result::Result<__BlPort<::blkit_core::compiled_graph::Joined>,String>{{
        #[allow(unused_mut)]
        let mut branches = branches.into_iter().map(|(label,part)|(label,part.0));
        match (node,kind) {{{joins} _=>::std::result::Result::Err(format!("invalid join {{node}}"))}}.map(__BlPort::new)
    }}
    fn batch(node:&::std::primitive::str,items:Vec<::blkit_core::compiled_graph::Item<__BlValue>>)->::std::result::Result<__BlPort<::blkit_core::compiled_graph::Aggregate>,String>{{
        let items = items.into_iter().map(|item|item.0);
        match node {{{batches} _=>::std::result::Result::Err(format!("invalid batch {{node}}"))}}.map(__BlPort::new)
    }}
    fn child_result(node:&::std::primitive::str,value: ::blkit_core::compiled_graph::End<__BlValue>)->::std::result::Result<__BlPort<::blkit_core::compiled_graph::ChildReturn>,String>{{
        match (node,value.0) {{{children} _=>::std::result::Result::Err(format!("invalid child result {{node}}"))}}.map(__BlPort::new)
    }}
    fn result(value: ::blkit_core::compiled_graph::End<&__BlValue>)->::std::result::Result<::serde_json::Value,String>{{
        match value.0 {{{ends} _=>::std::result::Result::Err("invalid process result".into())}}
    }}
}}
"#
        )
        .unwrap();
    }
}

pub(super) fn emit_named_graphs(program: &Program, out: &mut String) -> Result<(), String> {
    let mut scope = Scope::default();
    let used: std::collections::HashSet<_> = program
        .processes
        .iter()
        .filter_map(|p| p.source_graph.as_ref())
        .flat_map(|g| &g.flows)
        .flat_map(|(from, to)| [from, to])
        .collect();
    for model in &program.decisions {
        let name = &model.name;
        if !used.contains(name) {
            continue;
        }
        let ty = if model.outputs.len() > 1 {
            format!("__BlOutputs_{name}")
        } else {
            rust_type(&model.output)
        };
        let checks = if model.outputs.len() > 1 {
            let ports = model
                .outputs
                .iter()
                .map(|(name, ty, _)| (name.clone(), ty.clone()))
                .collect::<Vec<_>>();
            restore_ports(&ports, true, program)
        } else {
            decision::decode_input_value("value", &model.output, program, "false")
        };
        scope.slot(name, "Node", &ty, &checks);
        writeln!(
            out,
            r#"
#[allow(non_camel_case_types)]
pub struct __BlTask_{name}({ty});
impl ::std::convert::From<__BlTask_{name}> for __BlPort<::blkit_core::compiled_graph::Task> {{
    fn from(value: __BlTask_{name}) -> Self {{ Self::new(__BlValue::Node_{name}(value.0)) }}
}}
impl ::blkit_core::compiled_graph::Producer<__BlData> for __BlTask_{name} {{
    const NODE: &'static ::std::primitive::str = {name:?};
}}
"#
        )
        .unwrap();
        if program
            .processes
            .iter()
            .filter_map(|p| p.source_graph.as_ref())
            .any(|graph| graph.multi_instances.iter().any(|m| m.node == *name))
        {
            scope.slot(name, "Batch", &format!("Vec<{ty}>"), &checks);
            scope.payload(
                "Item",
                name,
                &format!("Item_{name}"),
                &decision::decode_input_value("value", &model.inputs[0].1, program, "false"),
            );
            writeln!(
                scope.variants,
                "Item_{name}({}),",
                rust_type(&model.inputs[0].1)
            )
            .unwrap();
            writeln!(scope.batches,"{name:?}=>::std::result::Result::Ok(__BlValue::Batch_{name}(items.map(|item| match item {{__BlValue::Node_{name}(value)=>::std::result::Result::Ok(value),_=>::std::result::Result::Err(\"invalid batch result\".to_string())}}).collect::<::std::result::Result<Vec<_>,String>>()?)),").unwrap();
        }
    }
    for peer in &program.peer_nodes {
        let name = &peer.name;
        if !used.contains(name) {
            continue;
        }
        match &peer.kind {
            PeerKind::Ai(task) => {
                ai::emit(out, name, task);
                scope.slot(name, "Node", &format!("__BlAi_{name}"), "");
            }
            PeerKind::Http(request) => {
                http::emit(out, name, request);
                scope.slot(name, "Node", &format!("__BlHttp_{name}"), "");
            }
            PeerKind::Start { outputs } => {
                emit_record(out, &format!("__BlStart_{name}"), outputs);
                writeln!(scope.variants, "Start_{name}(__BlStart_{name}),").unwrap();
            }
            PeerKind::InputRequest { outputs, .. } => {
                if program
                    .processes
                    .iter()
                    .filter_map(|p| p.source_graph.as_ref())
                    .flat_map(|g| &g.bindings)
                    .any(|binding| binding.source == *name && binding.attachment_index().is_some())
                {
                    writeln!(scope.fields,r#"#[serde(skip_serializing_if="::std::option::Option::is_none")] request_{name}: ::std::option::Option<::std::primitive::u64>,"#).unwrap();
                    writeln!(scope.mark_reply,"if node=={name:?}{{fields.request_{name}=::std::option::Option::Some(id);}}").unwrap();
                    writeln!(
                        scope.clear,
                        "if node=={name:?}{{fields.request_{name}=::std::option::Option::None;}}"
                    )
                    .unwrap();
                    writeln!(scope.intersect,"if fields.Node_{name}!=other.Node_{name} || fields.request_{name}!=other.request_{name} {{fields.request_{name}=::std::option::Option::None;fields.Node_{name}=::std::option::Option::None;}}").unwrap();
                    writeln!(scope.restore_fields,r#"if fields.Node_{name}.is_some()!=fields.request_{name}.is_some() {{return ::std::result::Result::Err("invalid reply binding".into())}}"#).unwrap();
                }
                let ty = format!("__BlReply_{name}");
                emit_record(out, &ty, outputs);
                scope.slot(name, "Node", &ty, &restore_ports(outputs, true, program));
            }
            PeerKind::Join {
                kind,
                inputs,
                outputs,
                ..
            } => scope.join(name, kind, inputs, &outputs[0].1, program),
            PeerKind::Subprocess {
                process, outputs, ..
            } => {
                let ty = if outputs.len() == 1 {
                    rust_type(&outputs[0].1)
                } else {
                    format!("__BlEnd_{process}")
                };
                scope.slot(name, "Node", &ty, &restore_ports(outputs, false, program));
                writeln!(
                    scope.children,
                    "({name:?},__BlValue::End_{process}(value))=>::std::result::Result::Ok(__BlValue::Node_{name}(value)),"
                )
                .unwrap();
            }
            _ => {}
        }
    }
    for process in &program.processes {
        let Some(graph) = &process.source_graph else {
            continue;
        };
        let name = &process.name;
        let start = child_start(name, program)?;
        if let Some(PeerKind::Start { outputs }) = program
            .peer_nodes
            .iter()
            .find(|p| p.name == start)
            .map(|p| &p.kind)
        {
            scope.payload(
                "Start",
                name,
                &format!("Start_{start}"),
                &check_record_fields(outputs, program, "true"),
            );
        }
        let ports = program
            .peer_nodes
            .iter()
            .find_map(|peer| match &peer.kind {
                PeerKind::End { inputs }
                    if graph.flows.iter().any(|(_, target)| *target == peer.name) =>
                {
                    Some(inputs)
                }
                _ => None,
            })
            .or_else(|| {
                program.peer_nodes.iter().find_map(|peer| match &peer.kind {
                    PeerKind::Subprocess {
                        process, outputs, ..
                    } if process == name => Some(outputs),
                    _ => None,
                })
            });
        if let Some(ports) = ports {
            let ty = if ports.len() == 1 {
                rust_type(&ports[0].1)
            } else {
                let ty = format!("__BlEnd_{name}");
                emit_record(out, &ty, ports);
                ty
            };
            scope.payload(
                "End",
                name,
                &format!("End_{name}"),
                &restore_ports(ports, false, program),
            );
            writeln!(scope.variants, "End_{name}({ty}),").unwrap();
            writeln!(scope.ends,"__BlValue::End_{name}(result)=>::serde_json::to_value(result).map_err(|e|e.to_string()),").unwrap();
        }
    }
    scope.emit(out, &boundary::metadata(program)?);
    out.push_str("#[allow(unused_variables,unused_parens)]\npub fn named_graph_definitions() -> Vec<::blkit_core::compiled_graph::CompiledGraph<__BlData>> { vec![\n");
    for process in program
        .processes
        .iter()
        .filter(|p| p.source_graph.is_some())
    {
        emit_source_graph(process, program, out)?;
    }
    out.push_str("] }\n");
    Ok(())
}
