use super::*;
use crate::graph::http::Request;
use std::fmt::Write as _;

pub(super) fn emit(out: &mut String, name: &str, request: &Request) {
    let ty = rust_type(&request.outputs[0].1);
    writeln!(
        out,
        r#"
#[derive(Debug,Clone,PartialEq,::serde::Serialize,::serde::Deserialize)]
#[allow(non_camel_case_types)]
#[serde(deny_unknown_fields)]
pub enum __BlHttp_{name} {{
    Success({ty}),
    Diagnostic(String,::std::option::Option<Number>),
}}
impl ::std::convert::From<__BlHttp_{name}> for __BlPort<::blkit_core::compiled_graph::Task> {{
    fn from(value: __BlHttp_{name}) -> Self {{ Self::new(__BlValue::Node_{name}(value)) }}
}}
impl ::blkit_core::compiled_graph::Producer<__BlData> for __BlHttp_{name} {{
    const NODE: &'static ::std::primitive::str = {name:?};
}}"#
    )
    .unwrap();
}

pub(super) fn read(node: &str, port: &str) -> String {
    let variant = match port {
        "reason" => "Diagnostic(value,_)",
        "status" => "Diagnostic(_,value)",
        _ => "Success(value)",
    };
    format!(
        "values.Node_{node}.as_ref().and_then(|slot|match &slot.0 {{__BlHttp_{node}::{variant}=>::std::option::Option::Some(value.clone()),_=>::std::option::Option::None}})"
    )
}

pub(super) fn node(
    name: &str,
    request: &Request,
    program: &Program,
    bindings: Vec<String>,
) -> String {
    let service = format!(
        "::blkit_core::outbound::Service {{ name: {:?}, bearer: {} }}",
        request.service, program.http_services[&request.service]
    );
    let retry = super::graph::retry_expression(request.retry.as_ref());
    let timeout = request.timeout.as_millis();
    let provider = request.provider;
    let path = &request.path;
    let mut setup = String::new();
    let mut inputs = String::new();
    for (i, ((port, ty), bound)) in request.inputs.iter().zip(bindings).enumerate() {
        write!(setup, "let argument_{i}: {} = {bound};", rust_type(ty)).unwrap();
        write!(inputs, r#"inputs.insert({port:?}.into(), ::serde_json::to_value(&argument_{i}).map_err(|_| "invalid HTTP mock input")?);"#).unwrap();
    }
    let mut encode = String::new();
    for (wire, port) in &request.mapping {
        let i = request
            .inputs
            .iter()
            .position(|(input, _)| input == port)
            .unwrap();
        if request.post {
            write!(encode, "body.field({wire:?},&argument_{i})?;").unwrap();
        } else if matches!(&request.inputs[i].1, Type::Named(name) if name == "String") {
            write!(encode, "({wire:?},argument_{i}.as_str()),").unwrap();
        } else {
            write!(encode, "({wire:?},&argument_{i}.to_string()),").unwrap();
        }
    }
    let map_mut = if inputs.is_empty() { "" } else { "mut " };
    let encode = if request.post {
        let mutable = if encode.is_empty() { "" } else { "mut " };
        format!(
            "let {mutable}body=::blkit_core::outbound::Body::default();{encode}let body=::std::option::Option::Some(body.finish()?);let query=String::new();"
        )
    } else {
        format!(
            "let query=::blkit_core::outbound::query(&[{encode}])?;let body=::std::option::Option::None;"
        )
    };
    format!(
        r#"::blkit_core::compiled_graph::GraphNodeKind::Http(
        ::blkit_core::outbound::Http::<__BlData>::bind::<__BlHttp_{name}>(
            {service},
            |source,values,mock|{{
                {setup}
                {encode}
                ::std::result::Result::Ok(::blkit_core::outbound::Request {{
                    service: {service}, path: {path:?}, query, body, provider: {provider},
                    timeout: ::std::time::Duration::from_millis({timeout}), retry: {retry},
                    namespace:NAMESPACE,version:VERSION,peer:{name:?},
                    inputs: if mock {{
                        let {map_mut}inputs = ::serde_json::Map::new();
                        {inputs}
                        ::serde_json::Value::Object(inputs)
                    }} else {{ ::serde_json::Value::Null }},
                }})
            }},
            |bytes|::blkit_core::outbound::decode(bytes).map(__BlHttp_{name}::Success),
            |reason,status|__BlHttp_{name}::Diagnostic(reason.into(),status.map(Number::from)),
        )
    )"#
    )
}
