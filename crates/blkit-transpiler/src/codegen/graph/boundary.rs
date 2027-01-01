use super::*;
use crate::graph::Trigger;

pub(super) fn metadata(program: &Program) -> Result<String, String> {
    let mut arms = String::new();
    for process in &program.processes {
        let Some(graph) = &process.source_graph else {
            continue;
        };
        if graph.events.is_empty() {
            continue;
        }
        let start = child_start(&process.name, program)?;
        let mut handlers = String::new();
        for (&index, name) in &graph.events {
            let host = &graph.flows[index].0;
            let event = program
                .boundaries
                .iter()
                .find(|e| e.name == *name && e.host == *host)
                .ok_or("unknown boundary")?;
            let trigger = match &event.trigger {
                Trigger::Timer(duration) => format!("Timer({})", duration.as_millis()),
                Trigger::Condition(predicate) => {
                    let (expr, refs) = crate::graph::route_expression(predicate, graph, program)?;
                    let mut vars = String::new();
                    let mut env = HashMap::new();
                    let mut watched = Vec::new();
                    for (i, (node, port, ty)) in refs.into_iter().enumerate() {
                        let read = read_port(graph, program, &node, &port);
                        let read = if let Some(split) =
                            semantic::observation_split(graph, program, start, host, &node)?
                        {
                            watched.push((node.clone(), split));
                            format!(
                                "{{ let Some(values)=observed({node:?}) else {{ return Ok(None); }}; {read} }}"
                            )
                        } else {
                            read
                        };
                        let var = format!("__bl_route_{i}");
                        writeln!(vars, "let Some({var})=({read}) else {{return Ok(None);}};")
                            .unwrap();
                        env.insert(var, ty);
                    }
                    watched.sort_unstable();
                    watched.dedup();
                    let result = emit_typed_expr(
                        &expr,
                        program,
                        &[],
                        &env,
                        Some(&Type::Named("Bool".into())),
                    );
                    format!(
                        "Condition {{ watched: &{watched:?}, evaluate: |source,values,observed| {{ {vars} Ok(Some({result})) }} }}"
                    )
                }
                Trigger::Error(filter) => {
                    let outbound = program.peer_nodes.iter().any(|p| {
                        p.name == *host && matches!(p.kind, PeerKind::Ai(_) | PeerKind::Http(_))
                    });
                    let env = semantic::filter_types(outbound);
                    let result = filter.as_ref().map_or_else(
                        || "true".into(),
                        |expr| {
                            emit_typed_expr(
                                expr,
                                program,
                                &[],
                                &env,
                                Some(&Type::Named("Bool".into())),
                            )
                        },
                    );
                    format!(
                        "Error(|outcome,reason,status| {{let outcome=String::from(outcome); let reason=String::from(reason); let status=status.map(Number::from); Ok({result})}})"
                    )
                }
            };
            writeln!(handlers,"::blkit_core::compiled_graph::Boundary {{ link:{index}, name:{name:?}, interrupting:{}, trigger: ::blkit_core::compiled_graph::Trigger::{trigger} }},",event.interrupting).unwrap();
        }
        writeln!(arms, "{:?} => &[{handlers}],", process.name).unwrap();
    }
    if arms.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "fn boundaries(process:&str)->&'static [::blkit_core::compiled_graph::Boundary<Self>] {{match process {{ {arms} _ => &[] }} }}"
    ))
}
