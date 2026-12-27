use super::*;
use crate::graph::ai::{Format, Task, attachment};
use serde_json::{Value, json};
use std::fmt::Write as _;

fn object(fields: &[(String, Type)], program: &Program) -> Value {
    let properties: serde_json::Map<_, _> = fields
        .iter()
        .map(|(name, ty)| (name.clone(), schema(ty, program)))
        .collect();
    let required: Vec<_> = fields.iter().map(|(name, _)| name).collect();
    json!({"type":"object","additionalProperties":false,"required":required,"properties":properties})
}

fn schema(ty: &Type, program: &Program) -> Value {
    match ty {
        Type::Named(name) => match name.as_str() {
            "String" => json!({"type":"string"}),
            "Bool" => json!({"type":"boolean"}),
            "Number" => json!({"type":"string","pattern":r"^-?(0|[1-9][0-9]*)(\.[0-9]+)?$"}),
            _ => object(
                &program
                    .records
                    .iter()
                    .find(|r| r.name == *name)
                    .expect("validated AI record")
                    .fields,
                program,
            ),
        },
        Type::Generic(kind, inner) if kind == "List" => {
            json!({"type":"array","items":schema(inner,program)})
        }
        Type::Generic(_, inner) => json!({"anyOf":[schema(inner,program),{"type":"null"}]}),
    }
}

pub(super) fn emit(out: &mut String, name: &str, task: &Task) {
    let values: Vec<_> = task
        .inputs
        .iter()
        .filter(|(_, t)| !attachment(t))
        .cloned()
        .collect();
    graph::emit_record(out, &format!("__BlAiInput_{name}"), &values);
    let ty = rust_type(&task.outputs[0].1);
    let files = task
        .files
        .iter()
        .map(|f| format!("{}: ::blkit_core::inference::FileRef,", f.port))
        .collect::<String>();
    writeln!(
        out,
        r#"
#[derive(Debug,Clone,PartialEq,::serde::Serialize,::serde::Deserialize)]
#[allow(non_camel_case_types,non_snake_case)]
#[serde(deny_unknown_fields)]
pub struct __BlAiFiles_{name} {{ {files} }}
#[derive(Debug,Clone,PartialEq,::serde::Serialize,::serde::Deserialize)]
#[allow(non_camel_case_types)]
#[serde(deny_unknown_fields)]
pub enum __BlAi_{name} {{
    Success({ty},__BlAiFiles_{name}),
    Diagnostic(String,::std::option::Option<Number>),
}}
impl ::std::convert::From<__BlAi_{name}> for __BlPort<::blkit_core::compiled_graph::Task> {{
    fn from(value:__BlAi_{name})->Self{{ Self::new(__BlValue::Node_{name}(value)) }}
}}
impl ::blkit_core::compiled_graph::Producer<__BlData> for __BlAi_{name} {{
    const NODE: &'static ::std::primitive::str={name:?};
}}"#
    )
    .unwrap();
}

pub(super) fn read(node: &str, port: &str, task: &Task) -> String {
    let (variant, expression) = match port {
        "reason" => ("Diagnostic(value,_)", "value.clone()".into()),
        "status" => ("Diagnostic(_,value)", "value.clone()".into()),
        _ if port == task.outputs[0].0 => ("Success(value,_)", "value.clone()".into()),
        _ => (
            "Success(_,files)",
            format!(
                "::blkit_core::inference::Selection::Generated{{peer:{node:?},port:{port:?},file:files.{port}.clone()}}"
            ),
        ),
    };
    format!(
        "values.Node_{node}.as_ref().and_then(|slot|match &slot.0 {{__BlAi_{node}::{variant}=>::std::option::Option::Some({expression}),_=>::std::option::Option::None}})"
    )
}

pub(super) fn node(name: &str, task: &Task, program: &Program, bindings: Vec<String>) -> String {
    let ty = &task.outputs[0].1;
    let schema = object(&[("result".into(), ty.clone())], program).to_string();
    let mut values = String::new();
    let mut files = String::new();
    for ((port, t), bound) in task.inputs.iter().zip(bindings) {
        if attachment(t) {
            write!(files, "({port:?},{bound}),").unwrap();
        } else {
            write!(values, "{port}: {bound},").unwrap();
        }
    }
    let mut render = String::new();
    let mut refs = String::new();
    for (index, f) in task.files.iter().enumerate() {
        let port = &f.port;
        let (media, bytes) = match f.format {
            Format::Json => (
                "application/json",
                r#"::serde_json::to_vec(value).map_err(|_|"invalid_response")?"#.into(),
            ),
            Format::Text | Format::Markdown => {
                let field = f
                    .field
                    .as_ref()
                    .map(|field| format!(".{}", rust_record_field(program, &ty.to_string(), field)))
                    .unwrap_or_default();
                (
                    if f.format == Format::Text {
                        "text/plain"
                    } else {
                        "text/markdown"
                    },
                    format!("value{field}.as_bytes().to_vec()"),
                )
            }
        };
        write!(
            render,
            "::blkit_core::inference::Rendered{{port:{port:?},media:{media:?},bytes: {bytes}}},"
        )
        .unwrap();
        write!(
            refs,
            r#"{port}: files.get({index}).ok_or("missing generated attachment")?.clone(),"#
        )
        .unwrap();
    }
    let service = &task.service;
    let prompt = &task.prompt;
    let timeout = task.timeout.as_millis();
    let reads = !files.is_empty();
    let writes = !render.is_empty();
    let result = rust_type(ty);
    format!(
        r#"::blkit_core::compiled_graph::GraphNodeKind::Ai(
        ::blkit_core::inference::Inference::<__BlData>::bind::<__BlAi_{name},{result}>(
            ::blkit_core::inference::Contract{{
                namespace:NAMESPACE,version:VERSION,service:{service:?},prompt:{prompt:?},schema:{schema:?},
                timeout: ::std::time::Duration::from_millis({timeout}), reads_files:{reads}, produces_files:{writes},
            }},
            |source,values|{{
                let input=__BlAiInput_{name}{{{values}}};
                ::std::result::Result::Ok(::blkit_core::inference::Bound{{
                    values: ::serde_json::to_value(input).map_err(|_|"invalid_input")?,
                    files:vec![{files}],
                }})
            }},
            |value|::std::result::Result::Ok(vec![{render}]),
            |result,files|::std::result::Result::Ok(__BlAi_{name}::Success(result,__BlAiFiles_{name}{{{refs}}})),
            |code,status|__BlAi_{name}::Diagnostic(code.into(),status.map(Number::from))
        )
    )"#
    )
}
