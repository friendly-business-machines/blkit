use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, NaiveTime};
use rust_decimal::Decimal;

use crate::{
    Program, Type,
    decision::{DecisionKind, DecisionModel, DecisionTable, Knowledge},
    expr::{Expr, Stmt},
    graph::{NamedGraph, NodeKind, PeerKind, SourceGraph},
};

mod constraints;
mod decision;
mod graph;
pub(crate) mod types;

use decision::check_decision;
pub(crate) use graph::named_scopes;
use graph::{check_named_graph, check_source_graph};
pub(crate) use types::*;
pub(crate) use types::{builtin, infer_with};

fn resolve_request_type<'a>(
    ty: &Type,
    program: &'a Program,
    names: &HashSet<&str>,
    checked: &mut HashSet<&'a str>,
) -> Result<(), String> {
    resolve(ty, names, program)?;
    match ty {
        Type::Named(name) if name == "DictionaryEntry" => {
            return Err("DictionaryEntry requires a type argument in input_request output".into());
        }
        Type::Named(name) => {
            if let Some(record) = program.records.iter().find(|record| record.name == *name)
                && checked.insert(&record.name)
            {
                for (_, field_type) in &record.fields {
                    resolve_request_type(field_type, program, names, checked)?;
                }
            }
        }
        Type::Generic(_, inner) => resolve_request_type(inner, program, names, checked)?,
    }
    Ok(())
}

pub fn validate(program: &Program) -> Result<(), String> {
    let mut names: HashSet<&str> = [
        "Bool",
        "String",
        "Number",
        "Date",
        "DateTime",
        "Time",
        "DTDuration",
        "YMDuration",
        "Calendar",
        "CalendarEntry",
        "List",
        "Dictionary",
        "DictionaryEntry",
        "Table",
        "Value",
    ]
    .into_iter()
    .collect();
    let mut request_types = names.clone();
    let has_graph = program
        .processes
        .iter()
        .any(|process| process.named_graph.is_some() || process.source_graph.is_some());
    let mut generated = HashSet::new();
    for decision in &program.decisions {
        if decision.outputs.len() > 1 {
            generated.insert(format!("__BlOutputs_{}", decision.name));
        }
    }
    if has_graph {
        generated.extend(["__BlData", "__BlValue", "__BlFields"].map(String::from));
        for peer in &program.peer_nodes {
            match &peer.kind {
                PeerKind::Start { .. } => generated.insert(format!("__BlStart_{}", peer.name)),
                PeerKind::InputRequest { .. } => {
                    generated.insert(format!("__BlReply_{}", peer.name))
                }
                _ => continue,
            };
        }
        for process in &program.processes {
            generated.insert(format!("__BlEnd_{}", process.name));
        }
    }
    for name in program
        .records
        .iter()
        .map(|r| r.name.as_str())
        .chain(program.enums.iter().map(|e| e.name.as_str()))
        .chain(program.processes.iter().map(|p| p.name.as_str()))
        .chain(program.tasks.iter().map(|t| t.name.as_str()))
        .chain(program.decisions.iter().map(|d| d.name.as_str()))
        .chain(program.peer_nodes.iter().map(|node| node.name.as_str()))
    {
        check_name(name)?;
        if generated.contains(name)
            || matches!(
                name,
                "__bl_required_nullable" | "Vec" | "NAMESPACE" | "VERSION" | "rust_decimal"
            )
            || (has_graph && matches!(name, "graph_definitions" | "named_graph_definitions"))
        {
            return Err(format!("reserved generated name: {name}"));
        }
        if !names.insert(name) {
            return Err(format!("duplicate declaration: {name}"));
        }
    }
    request_types.extend(program.records.iter().map(|record| record.name.as_str()));
    request_types.extend(program.enums.iter().map(|item| item.name.as_str()));
    for (task, definition) in &program.external_tasks {
        resolve(&definition.input, &names, program).map_err(|e| format!("{task}: {e}"))?;
        resolve(&definition.output, &names, program).map_err(|e| format!("{task}: {e}"))?;
    }
    for record in &program.records {
        let mut fields = HashSet::new();
        for (name, ty) in &record.fields {
            if crate::compiler::identifier(name) {
                check_name(name)?;
            }
            if !fields.insert(name) {
                return Err(format!("duplicate field: {name}"));
            }
            resolve(ty, &names, program)?;
        }
    }
    let mut visited = HashSet::new();
    for index in 0..program.records.len() {
        if record_cycle(index, program, &mut HashSet::new(), &mut visited) {
            return Err(format!(
                "recursive by-value record: {}",
                program.records[index].name
            ));
        }
    }
    let mut visited = HashSet::new();
    for index in 0..program.records.len() {
        if table_schema_cycle(index, program, &mut HashSet::new(), &mut visited) {
            return Err(format!(
                "recursive inline Table schema: {}; break the cycle between Table row schemas",
                program.records[index].name
            ));
        }
    }
    for item in &program.enums {
        let mut variants = HashSet::new();
        for variant in &item.variants {
            check_name(variant)?;
            if !variants.insert(variant) {
                return Err(format!("duplicate variant: {variant}"));
            }
        }
    }
    for peer in &program.peer_nodes {
        if peer.name == "timeout" {
            return Err("reserved process node name: timeout".into());
        }
        match &peer.kind {
            PeerKind::Split { kind } | PeerKind::Join { kind, .. }
                if !matches!(*kind, "xor" | "or" | "and") =>
            {
                return Err(format!("invalid gateway kind: {kind}"));
            }
            PeerKind::Terminal { kind } if !matches!(*kind, "Error" | "Cancel" | "Terminate") => {
                return Err(format!("invalid terminal kind: {kind}"));
            }
            _ => {}
        }
        let (inputs, outputs) = match &peer.kind {
            PeerKind::Start { outputs } | PeerKind::InputRequest { outputs, .. } => {
                (&[][..], outputs.as_slice())
            }
            PeerKind::End { inputs } => (inputs.as_slice(), &[][..]),
            PeerKind::Split { .. }
            | PeerKind::Terminal { .. }
            | PeerKind::PauseFor(_)
            | PeerKind::PauseUntil { .. } => (&[][..], &[][..]),
            PeerKind::Subprocess {
                inputs, outputs, ..
            } => (inputs.as_slice(), outputs.as_slice()),
            PeerKind::Join {
                inputs, outputs, ..
            } => (inputs.as_slice(), outputs.as_slice()),
        };
        let mut checked_records = HashSet::new();
        for (name, ty) in inputs.iter().chain(outputs) {
            check_name(name)?;
            if matches!(peer.kind, PeerKind::InputRequest { .. }) {
                resolve_request_type(ty, program, &request_types, &mut checked_records)?;
            } else {
                resolve(ty, &names, program)?;
            }
        }
    }
    for model in &program.decisions {
        check_decision(model, program, &names)?;
    }
    for process in program.tasks.iter().chain(&program.processes) {
        if let Some(retry) = &process.retry {
            if retry.retry_for.is_zero() {
                return Err(format!("retry_for must be positive in {}", process.name));
            }
            if retry.retry_delay.is_zero() {
                return Err(format!("retry_delay must be positive in {}", process.name));
            }
        }
        if let Some(graph) = &process.source_graph {
            check_source_graph(graph, program, process.deadline.is_some())?;
            continue;
        }
        check_name(&process.input)?;
        resolve(&process.input_type, &names, program)?;
        resolve(&process.output, &names, program)?;
        if let Some(graph) = &process.named_graph {
            check_named_graph(graph, process.deadline.is_some())?;
            named_scopes(graph, process, program)?;
        } else {
            check_block(
                &process.body,
                &process.input,
                &process.input_type,
                &process.output,
                program,
            )?;
            if !returns(&process.body) {
                return Err(format!("missing return in process {}", process.name));
            }
        }
    }
    fn visit_process<'a>(
        name: &'a str,
        program: &'a Program,
        active: &mut HashSet<&'a str>,
        done: &mut HashSet<&'a str>,
    ) -> Result<(), String> {
        if done.contains(name) {
            return Ok(());
        }
        if !active.insert(name) {
            return Err(format!("recursive subprocess call: {name}"));
        }
        let process = program
            .processes
            .iter()
            .find(|item| item.name == name)
            .unwrap();
        if let Some(graph) = &process.named_graph {
            for node in &graph.nodes {
                if let NodeKind::Subprocess { process: child, .. } = &node.kind {
                    let child = program
                        .processes
                        .iter()
                        .find(|item| item.name == *child)
                        .ok_or_else(|| format!("unknown subprocess: {child}"))?;
                    visit_process(&child.name, program, active, done)?;
                }
            }
        }
        if let Some(graph) = &process.source_graph {
            for peer in &program.peer_nodes {
                if graph
                    .flows
                    .iter()
                    .any(|(source, target)| source == &peer.name || target == &peer.name)
                    && let PeerKind::Subprocess { process: child, .. } = &peer.kind
                {
                    let child = program
                        .processes
                        .iter()
                        .find(|item| item.name == *child)
                        .ok_or_else(|| format!("unknown subprocess: {child}"))?;
                    visit_process(&child.name, program, active, done)?;
                }
            }
        }
        active.remove(name);
        done.insert(name);
        Ok(())
    }
    let mut done = HashSet::new();
    for process in &program.processes {
        visit_process(&process.name, program, &mut HashSet::new(), &mut done)?;
    }
    Ok(())
}
