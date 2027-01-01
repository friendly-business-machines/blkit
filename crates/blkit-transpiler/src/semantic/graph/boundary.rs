use super::*;
use crate::graph::{Boundary, Trigger};

fn predicate(expr: &Expr, env: &HashMap<String, Type>, program: &Program) -> Result<(), String> {
    let mut calls = vec![];
    crate::decision::expr_calls(expr, &mut calls);
    if calls.iter().any(|name| matches!(*name, "now" | "today")) {
        return Err("boundary predicates cannot read the clock".into());
    }
    let boolean = Type::Named("Bool".into());
    if infer_with(expr, Some(&boolean), env, program, &[])? != boolean {
        return Err("boundary predicate must be Bool".into());
    }
    Ok(())
}

pub(crate) fn filter_types(http_or_ai: bool) -> HashMap<String, Type> {
    let mut env = HashMap::from([
        ("outcome".into(), Type::Named("String".into())),
        ("reason".into(), Type::Named("String".into())),
    ]);
    if http_or_ai {
        env.insert(
            "status".into(),
            Type::Generic("Nullable".into(), Box::new(Type::Named("Number".into()))),
        );
    }
    env
}

pub(crate) fn declarations(program: &Program) -> Result<(), String> {
    let mut pairs = HashSet::new();
    for event in &program.boundaries {
        let Boundary {
            host,
            name,
            trigger,
            interrupting,
        } = event;
        check_name(name)?;
        if !pairs.insert((host, name)) {
            return Err(format!("duplicate boundary: {host}.{name}"));
        }
        let port = |(n, _): &(String, Type)| n == name;
        let peer = program
            .peer_nodes
            .iter()
            .find(|n| n.name == *host)
            .map(|n| &n.kind);
        let collision = match peer {
            Some(PeerKind::Http(call)) => call.inputs.iter().chain(&call.outputs).any(port),
            Some(PeerKind::Ai(call)) => call.inputs.iter().chain(&call.outputs).any(port),
            Some(PeerKind::Subprocess {
                inputs, outputs, ..
            }) => inputs.iter().chain(outputs).any(port),
            Some(PeerKind::InputRequest { outputs, .. }) => outputs.iter().any(port),
            Some(PeerKind::PauseFor(_)) => false,
            Some(PeerKind::PauseUntil { input }) => input == name,
            None if let Some(task) = program.decisions.iter().find(|d| d.name == *host) => {
                task.inputs.iter().any(port) || task.outputs.iter().any(|(n, _, _)| n == name)
            }
            _ => return Err(format!("invalid boundary host: {host}.{name}")),
        };
        if collision {
            return Err(format!("boundary conflicts with port: {host}.{name}"));
        }
        match trigger {
            Trigger::Error(filter) => {
                let outbound = matches!(peer, Some(PeerKind::Http(_) | PeerKind::Ai(_)));
                if !interrupting || !(outbound || matches!(peer, Some(PeerKind::Subprocess { .. })))
                {
                    return Err(format!("invalid boundary_error: {host}.{name}"));
                }
                if let Some(expr) = filter {
                    predicate(expr, &filter_types(outbound), program)
                        .map_err(|e| format!("{host}.{name}: {e}"))?;
                }
            }
            Trigger::Timer(d) if d.is_zero() || i64::try_from(d.as_millis()).is_err() => {
                return Err(format!("invalid boundary_timer: {host}.{name}"));
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn selected<'a>(
    graph: &SourceGraph,
    program: &'a Program,
) -> Result<HashMap<usize, &'a Boundary>, String> {
    let mut selected = HashMap::new();
    let mut seen = HashSet::new();
    let mut fallback = HashSet::new();
    for (&index, name) in &graph.events {
        let (host, _) = graph.flows.get(index).ok_or("missing boundary flow")?;
        let event = program
            .boundaries
            .iter()
            .find(|e| e.host == *host && e.name == *name)
            .ok_or_else(|| format!("unknown boundary: {host}.{name}"))?;
        if !seen.insert((host, name)) || graph.routes.iter().any(|r| r.flow_index == index) {
            return Err(format!(
                "duplicate or modified boundary flow: {host}.{name}"
            ));
        }
        if let Trigger::Error(filter) = &event.trigger {
            if fallback.contains(host) || graph.routes.iter().any(|r| r.source==*host
                 && matches!(r.outcome.as_deref(), Some(label) if !matches!(label,"cancel" | "terminate"))) {
                return Err(format!("conflicting error handlers: {host}.{name}"));
            }
            if filter.is_none() {
                fallback.insert(host);
            }
        }
        selected.insert(index, event);
    }
    Ok(selected)
}

#[derive(Clone, Default, PartialEq)]
struct Position {
    side: Option<usize>,
    // The edge index identifies the branch within the split.
    branches: Vec<usize>,
}

fn positions<'a>(
    graph: &'a SourceGraph,
    program: &Program,
    start: &'a str,
    events: &HashMap<usize, &Boundary>,
) -> Result<HashMap<&'a str, Position>, String> {
    let mut positions = HashMap::new();
    let mut pending = vec![(start, Position::default())];
    let mut closed = HashSet::new();
    while let Some((node, mut position)) = pending.pop() {
        let kind = program
            .peer_nodes
            .iter()
            .find(|p| p.name == node)
            .map(|p| &p.kind);
        if let Some(PeerKind::Join { split, .. }) = kind {
            let index = position
                .branches
                .pop()
                .ok_or_else(|| format!("join outside split at {node}"))?;
            if graph.flows[index].0 != *split {
                return Err(format!("mismatched join at {node}"));
            }
        }
        if let Some(prior) = positions.insert(node, position.clone()) {
            if prior.side != position.side || prior.branches != position.branches {
                return Err(format!("incompatible boundary paths at {node}"));
            }
            continue;
        }
        match kind {
            Some(PeerKind::Terminal {
                kind: "BoundaryEnd",
            }) => {
                let id = position
                    .side
                    .ok_or_else(|| format!("ordinary flow to boundary_end {node}"))?;
                if !position.branches.is_empty() {
                    return Err(format!("unjoined side branch at {node}"));
                }
                closed.insert(id);
            }
            Some(PeerKind::End { .. } | PeerKind::Terminal { .. }) if position.side.is_some() => {
                return Err(format!("side branch escapes at {node}"));
            }
            Some(PeerKind::End { .. }) if !position.branches.is_empty() => {
                return Err(format!("unjoined boundary path at {node}"));
            }
            _ => {}
        }
        for (index, (_, to)) in graph
            .flows
            .iter()
            .enumerate()
            .filter(|(_, (from, _))| from == node)
        {
            let mut next = position.clone();
            if events.get(&index).is_some_and(|event| !event.interrupting) {
                next = Position {
                    side: Some(index),
                    branches: vec![],
                };
            } else if matches!(kind, Some(PeerKind::Split { .. })) {
                next.branches.push(index);
            }
            pending.push((to.as_str(), next));
        }
    }
    for (index, event) in events {
        if !event.interrupting && !closed.contains(index) {
            return Err(format!(
                "missing boundary_end for {}.{}",
                event.host, event.name
            ));
        }
    }
    Ok(positions)
}

pub(super) fn validate_paths(
    graph: &SourceGraph,
    program: &Program,
    start: &str,
    events: &HashMap<usize, &Boundary>,
    availability: &Availability<'_>,
) -> Result<(), String> {
    if events.is_empty()
        && !program.peer_nodes.iter().any(|p| {
            matches!(
                p.kind,
                PeerKind::Terminal {
                    kind: "BoundaryEnd"
                }
            ) && graph.flows.iter().any(|(_, to)| *to == p.name)
        })
    {
        return Ok(());
    }
    let positions = positions(graph, program, start, events)?;
    for event in events.values() {
        let Trigger::Condition(expr) = &event.trigger else {
            continue;
        };
        let host = &event.host;
        let (expr, refs) = crate::graph::route_expression(expr, graph, program)?;
        let mut env = HashMap::new();
        for (i, (source, port, ty)) in refs.into_iter().enumerate() {
            let key = availability.output(&source, &port);
            let sibling = common_split(graph, program, &positions, host, &source).is_some();
            if source == *host
                || key.1
                || crate::graph::ai::attachment(&ty)
                || (!sibling && availability.missing(host, &[key]).is_some())
            {
                return Err(format!(
                    "{source}.{port} unavailable at {host}.{}",
                    event.name
                ));
            }
            env.insert(format!("__bl_route_{i}"), ty);
        }
        predicate(&expr, &env, program).map_err(|e| format!("{host}.{}: {e}", event.name))?;
    }
    Ok(())
}

fn common_split<'a>(
    graph: &'a SourceGraph,
    program: &Program,
    positions: &HashMap<&str, Position>,
    host: &str,
    source: &str,
) -> Option<&'a str> {
    let producer = positions.get(source)?;
    let here = positions.get(host)?;
    if here.side != producer.side {
        return None;
    }
    let (&a, &b) = here
        .branches
        .iter()
        .zip(&producer.branches)
        .find(|(a, b)| a != b)?;
    let split = &graph.flows[a].0;
    if *split == graph.flows[b].0
        && program
            .peer_nodes
            .iter()
            .any(|p| p.name == *split && matches!(p.kind, PeerKind::Split { kind: "and" | "or" }))
        && !graph
            .routes
            .iter()
            .any(|r| r.fallback && [a, b].contains(&r.flow_index))
    {
        Some(split)
    } else {
        None
    }
}

pub(crate) fn observation_split<'a>(
    graph: &'a SourceGraph,
    program: &Program,
    start: &str,
    host: &str,
    source: &str,
) -> Result<Option<&'a str>, String> {
    let paths = positions(graph, program, start, &selected(graph, program)?)?;
    Ok(common_split(graph, program, &paths, host, source))
}
