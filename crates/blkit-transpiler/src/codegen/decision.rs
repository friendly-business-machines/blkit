use super::*;

fn table_item(
    table: &DecisionTable,
    values: &[Expr],
    result: &Type,
    program: &Program,
    knowledge: &[Knowledge],
    env: &HashMap<String, Type>,
) -> String {
    if table.outputs.len() == 1 {
        emit_typed_expr(
            &values[0],
            program,
            knowledge,
            env,
            Some(&table.outputs[0].1),
        )
    } else {
        let Type::Named(name) = (if matches!(result, Type::Generic(_, _)) {
            match result {
                Type::Generic(_, inner) => inner.as_ref(),
                _ => unreachable!(),
            }
        } else {
            result
        }) else {
            unreachable!()
        };
        format!(
            "{name} {{ {} }}",
            table
                .outputs
                .iter()
                .zip(values)
                .map(|((field, ty), expr)| format!(
                    "{field}: {}",
                    emit_typed_expr(expr, program, knowledge, env, Some(ty))
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn fresh_binding(env: &HashMap<String, Type>, base: &str) -> String {
    let mut name = base.to_owned();
    while env.contains_key(&name) {
        name.push('_');
    }
    name
}

fn emit_table(
    table: &DecisionTable,
    result: &Type,
    program: &Program,
    knowledge: &[Knowledge],
    env: &HashMap<String, Type>,
) -> String {
    let mut env = env.clone();
    let mut code = String::from("{\n");
    for (name, ty, expression) in &table.inputs {
        code.push_str(&format!(
            "let {name}: {} = {};\n",
            rust_type(ty),
            emit_typed_expr(expression, program, knowledge, &env, Some(ty))
        ));
        env.insert(name.clone(), ty.clone());
    }
    let matches = fresh_binding(&env, "__bl_matches");
    let priorities = fresh_binding(&env, "__bl_priorities");
    let ranked = fresh_binding(&env, "__bl_ranked");
    let item_type = if matches!(
        table.policy.as_str(),
        "RULE_ORDER" | "OUTPUT_ORDER" | "COLLECT"
    ) && table.aggregation.is_none()
    {
        if let Type::Generic(_, inner) = result {
            rust_type(inner)
        } else {
            rust_type(result)
        }
    } else if table.aggregation.as_deref() == Some("COUNT") {
        "()".into()
    } else {
        rust_type(result)
    };
    code.push_str(&format!(
        "let mut {matches}: Vec<{item_type}> = Vec::new();\n"
    ));
    for (condition, values) in &table.rules {
        code.push_str(&format!(
            "if {} {{ {matches}.push({}); }}\n",
            emit_typed_expr(
                condition,
                program,
                knowledge,
                &env,
                Some(&Type::Named("Bool".into()))
            ),
            if table.aggregation.as_deref() == Some("COUNT") {
                "()".into()
            } else {
                table_item(table, values, result, program, knowledge, &env)
            }
        ));
    }
    let fallback = table
        .default
        .as_ref()
        .map(|values| table_item(table, values, result, program, knowledge, &env));
    let absent = fallback
        .map(|value| format!("::std::result::Result::Ok({value})"))
        .unwrap_or_else(|| {
            "::std::result::Result::Err(String::from(\"no matching decision rule\"))".into()
        });
    let result_expr = match (table.policy.as_str(), table.aggregation.as_deref()) {
        ("UNIQUE", _) => format!(
            "if {matches}.len() > 1 {{ ::std::result::Result::Err(String::from(\"UNIQUE policy violation\")) }} else {{ {matches}.pop().map(::std::result::Result::Ok).unwrap_or_else(|| {absent}) }}"
        ),
        ("ANY", _) => format!(
            "if {matches}.windows(2).any(|pair| pair[0] != pair[1]) {{ ::std::result::Result::Err(String::from(\"ANY policy violation\")) }} else {{ {matches}.pop().map(::std::result::Result::Ok).unwrap_or_else(|| {absent}) }}"
        ),
        ("FIRST", _) => format!(
            "if {matches}.is_empty() {{ {absent} }} else {{ ::std::result::Result::Ok({matches}.remove(0)) }}"
        ),
        ("PRIORITY" | "OUTPUT_ORDER", _) => {
            let priority = table
                .priorities
                .iter()
                .map(|row| table_item(table, row, result, program, knowledge, &env))
                .collect::<Vec<_>>()
                .join(", ");
            let mut expression = format!(
                "let {priorities} = vec![{priority}]; let mut {ranked} = {matches}.into_iter().enumerate().map(|(position, value)| {priorities}.iter().position(|ranked| *ranked == value).map(|rank| (rank, position, value)).ok_or_else(|| String::from(\"unranked decision output\"))).collect::<::std::result::Result<Vec<_>, String>>()?; {ranked}.sort_by_key(|(rank, position, _)| (*rank, *position));"
            );
            if table.policy == "PRIORITY" {
                expression.push_str(&format!(" if {ranked}.is_empty() {{ {absent} }} else {{ ::std::result::Result::Ok({ranked}.remove(0).2) }}"));
            } else {
                let absent = table
                    .default
                    .as_ref()
                    .map(|values| {
                        format!(
                            "vec![{}]",
                            table_item(table, values, result, program, knowledge, &env)
                        )
                    })
                    .unwrap_or_else(|| "vec![]".into());
                expression.push_str(&format!(" if {ranked}.is_empty() {{ ::std::result::Result::Ok({absent}) }} else {{ ::std::result::Result::Ok({ranked}.into_iter().map(|(_, _, value)| value).collect()) }}"));
            }
            expression
        }
        ("RULE_ORDER" | "COLLECT", None) => {
            let absent = table
                .default
                .as_ref()
                .map(|values| {
                    format!(
                        "vec![{}]",
                        table_item(table, values, result, program, knowledge, &env)
                    )
                })
                .unwrap_or_else(|| "vec![]".into());
            format!(
                "if {matches}.is_empty() {{ ::std::result::Result::Ok({absent}) }} else {{ ::std::result::Result::Ok({matches}) }}"
            )
        }
        ("COLLECT", Some("COUNT")) => {
            let absent = table
                .default
                .as_ref()
                .map(|values| {
                    emit_typed_expr(
                        &values[0],
                        program,
                        knowledge,
                        &env,
                        Some(&Type::Named("Number".into())),
                    )
                })
                .unwrap_or_else(|| "Number::ZERO".into());
            format!(
                "if {matches}.is_empty() {{ ::std::result::Result::Ok({absent}) }} else {{ ::std::result::Result::Ok(Number::from({matches}.len() as ::std::primitive::u64)) }}"
            )
        }
        ("COLLECT", Some("SUM" | "MIN" | "MAX")) => {
            let operation = match table.aggregation.as_deref().unwrap() {
                "SUM" => {
                    "try_fold(Number::ZERO, |sum, value| ::blkit_core::number_ops::arithmetic(\"+\", sum, value))?"
                }
                "MIN" => "min().unwrap()",
                _ => "max().unwrap()",
            };
            format!(
                "if {matches}.is_empty() {{ {absent} }} else {{ ::std::result::Result::Ok({matches}.into_iter().{operation}) }}"
            )
        }
        _ => unreachable!(),
    };
    code.push_str(&result_expr);
    code.push_str("\n}");
    code
}

pub(super) fn validate_input_nulls(value: &str, ty: &Type, program: &Program) -> String {
    validate_boundary_value(value, ty, program, true)
}

pub(super) fn validate_output(value: &str, ty: &Type, program: &Program) -> String {
    validate_boundary_value(value, ty, program, false)
}

fn validate_boundary_value(
    value: &str,
    ty: &Type,
    program: &Program,
    reject_untyped_nulls: bool,
) -> String {
    match ty {
        Type::Generic(kind, inner) if kind == "Nullable" => {
            format!(
                "if let ::std::option::Option::Some(__bl_item) = &{value} {{ {} }}",
                validate_boundary_value("__bl_item", inner, program, reject_untyped_nulls)
            )
        }
        Type::Generic(kind, inner) if kind == "Table" => {
            let Type::Named(row) = inner.as_ref() else {
                unreachable!("validated table row type")
            };
            format!("{row}::__bl_check_table(&{value})?;")
        }
        Type::Generic(kind, inner) if kind == "List" || kind == "Dictionary" => {
            let iter = if kind == "List" {
                format!("{value}.iter()")
            } else {
                format!("{value}.values()")
            };
            format!(
                "for __bl_item in {iter} {{ {} }}",
                validate_boundary_value("__bl_item", inner, program, reject_untyped_nulls)
            )
        }
        Type::Generic(kind, inner) if kind == "DictionaryEntry" => validate_boundary_value(
            &format!("{value}.value"),
            inner,
            program,
            reject_untyped_nulls,
        ),
        Type::Named(name) if program.records.iter().any(|record| record.name == *name) => {
            let boundary = if reject_untyped_nulls {
                "input"
            } else {
                "output"
            };
            format!("{name}::__bl_check_{boundary}(&{value})?;")
        }
        Type::Named(name)
            if reject_untyped_nulls && matches!(name.as_str(), "Dictionary" | "Value") =>
        {
            format!("::blkit_core::dictionary::reject_null(&{value})?;")
        }
        _ => String::new(),
    }
}

// Decode through typed containers before any expression can inspect their tables.
pub(super) fn decode_input_value(
    value: &str,
    ty: &Type,
    program: &Program,
    reject_untyped_nulls: &str,
) -> String {
    match ty {
        Type::Generic(kind, inner) if kind == "Table" => {
            let Type::Named(row) = inner.as_ref() else {
                unreachable!("validated table row type")
            };
            format!("*{value} = {row}::__bl_decode_table({value})?;")
        }
        Type::Generic(kind, inner) if kind == "DictionaryEntry" => {
            format!(
                "{{ let __bl_item = &mut {value}.value; {} }}",
                decode_input_value("__bl_item", inner, program, reject_untyped_nulls)
            )
        }
        Type::Generic(kind, inner)
            if matches!(kind.as_str(), "Nullable" | "List" | "Dictionary") =>
        {
            let body = decode_input_value("__bl_item", inner, program, reject_untyped_nulls);
            if body.is_empty() {
                return String::new();
            }
            match kind.as_str() {
                "Nullable" => format!(
                    "if let ::std::option::Option::Some(__bl_item) = {value}.as_mut() {{ {body} }}"
                ),
                "List" => format!("for __bl_item in {value}.iter_mut() {{ {body} }}"),
                _ => format!("for __bl_item in {value}.values_mut() {{ {body} }}"),
            }
        }
        Type::Named(name) if program.records.iter().any(|record| record.name == *name) => {
            format!("{name}::__bl_decode_input({value}, {reject_untyped_nulls})?;")
        }
        Type::Named(name) if matches!(name.as_str(), "Dictionary" | "Value") => {
            format!(
                "if {reject_untyped_nulls} {{ ::blkit_core::dictionary::reject_null(&*{value})?; }}"
            )
        }
        _ => String::new(),
    }
}

pub(super) fn decode_input(
    value: &str,
    ty: &Type,
    program: &Program,
    reject_untyped_nulls: bool,
) -> String {
    let body = decode_input_value(
        "__bl_input",
        ty,
        program,
        if reject_untyped_nulls {
            "true"
        } else {
            "false"
        },
    );
    if body.is_empty() {
        return body;
    }
    format!("let mut {value} = {value}; {{ let __bl_input = &mut {value}; {body} }}")
}

// Rust macro hygiene keeps the definition's bindings separate from names at
// the call site. Introduce each definition after its dependencies, before the
// first calling node. The tuple evaluates arguments once in the caller.
fn emit_knowledge<'a>(
    name: &'a str,
    knowledge: &'a [Knowledge],
    emitted: &mut std::collections::HashSet<&'a str>,
    program: &Program,
    env: &HashMap<String, Type>,
    out: &mut String,
) {
    let Some(item) = knowledge
        .iter()
        .find(|item| item.braced && item.name == name)
    else {
        return;
    };
    if !emitted.insert(name) {
        return;
    }
    let mut dependencies = Vec::new();
    crate::decision::expr_calls(&item.body, &mut dependencies);
    for dependency in dependencies {
        emit_knowledge(dependency, knowledge, emitted, program, env, out);
    }
    let mut local = env.clone();
    local.extend(item.params.iter().cloned());
    let body = emit_typed_expr(&item.body, program, knowledge, &local, Some(&item.output));
    let params = item
        .params
        .iter()
        .map(|(name, _)| format!("{name},"))
        .collect::<String>();
    let types = item
        .params
        .iter()
        .map(|(_, ty)| format!("{},", rust_type(ty)))
        .collect::<String>();
    out.push_str(&format!(
        "macro_rules! __bl_call_{name} {{ ($args:expr) => {{{{ let ({params}): ({types}) = $args; let __bl_result: {} = {body}; __bl_result }}}} }}\n",
        rust_type(&item.output)
    ));
}

pub(super) fn emit_decision(model: &DecisionModel, program: &Program, out: &mut String) {
    let inputs = if model.braced {
        model
            .inputs
            .iter()
            .map(|(name, ty)| format!("{name}: {}", rust_type(ty)))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        format!("{}: {}", model.input, rust_type(&model.input_type))
    };
    let output = if model.braced && model.outputs.len() > 1 {
        let name = format!("__BlOutputs_{}", model.name);
        let ports = model
            .outputs
            .iter()
            .map(|(port, ty, _)| (port.clone(), ty.clone()))
            .collect::<Vec<_>>();
        graph::emit_record(out, &name, &ports);
        name
    } else {
        rust_type(&model.output)
    };
    out.push_str(&format!(
        "pub fn {}({inputs}) -> ::std::result::Result<{output}, String> {{\n",
        model.name
    ));
    let body_start = out.len();
    for (name, ty) in &model.inputs {
        out.push_str(&decode_input(name, ty, program, true));
    }
    let mut env: HashMap<String, Type> = model.inputs.iter().cloned().collect();
    env.extend(
        model
            .nodes
            .iter()
            .map(|node| (node.name.clone(), node.output.clone())),
    );
    let knowledge = &model.knowledge;
    let mut definitions = std::collections::HashSet::new();
    for item in knowledge {
        if item.braced {
            continue;
        }
        let fallible = expr_fallible(&item.body, knowledge);
        out.push_str(&format!(
            "fn {}({}) -> {} {{ {}{}{} }}\n",
            item.name,
            item.params
                .iter()
                .map(|(name, ty)| format!("{name}: {}", rust_type(ty)))
                .collect::<Vec<_>>()
                .join(", "),
            if fallible {
                format!("::std::result::Result<{}, String>", rust_type(&item.output))
            } else {
                rust_type(&item.output)
            },
            if fallible {
                "::std::result::Result::Ok("
            } else {
                ""
            },
            emit_typed_expr(
                &item.body,
                program,
                knowledge,
                &item.params.iter().cloned().collect(),
                Some(&item.output)
            ),
            if fallible { ")" } else { "" }
        ));
    }
    let mut emitted = std::collections::HashSet::new();
    while emitted.len() < model.nodes.len() {
        for node in &model.nodes {
            if emitted.contains(&node.name)
                || model
                    .links
                    .iter()
                    .any(|(from, to)| to == &node.name && !emitted.contains(from))
            {
                continue;
            }
            let mut calls = Vec::new();
            for expression in crate::decision::node_expressions(node) {
                crate::decision::expr_calls(expression, &mut calls);
            }
            for call in calls {
                emit_knowledge(call, knowledge, &mut definitions, program, &env, out);
            }
            let value = match &node.kind {
                DecisionKind::Literal(expr) => {
                    emit_typed_expr(expr, program, knowledge, &env, Some(&node.output))
                }
                DecisionKind::Context { entries, result } => {
                    let mut local_env = env.clone();
                    let mut declarations = Vec::new();
                    for (name, ty, expr) in entries {
                        declarations.push(format!(
                            "let {name}: {} = {};",
                            rust_type(ty),
                            emit_typed_expr(expr, program, knowledge, &local_env, Some(ty))
                        ));
                        local_env.insert(name.clone(), ty.clone());
                    }
                    format!(
                        "{{ {} {} }}",
                        declarations.join(" "),
                        emit_typed_expr(result, program, knowledge, &local_env, Some(&node.output))
                    )
                }
                DecisionKind::Table(table) => format!(
                    "(|| -> ::std::result::Result<{}, String> {{ {} }})()?",
                    rust_type(&node.output),
                    emit_table(table, &node.output, program, knowledge, &env)
                ),
            };
            out.push_str(&format!(
                "let {}: {} = {value};\n",
                node.name,
                rust_type(&node.output)
            ));
            emitted.insert(&node.name);
        }
    }
    if model.braced && model.outputs.len() > 1 {
        let fields = model
            .outputs
            .iter()
            .map(|(port, _, reference)| {
                format!("{port}: {}.clone()", reference.split('.').next().unwrap())
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "::std::result::Result::Ok({output} {{{fields}}})\n}}\n"
        ));
    } else {
        let validation = validate_output(&model.output_node, &model.output, program);
        out.push_str(&format!(
            "{validation}::std::result::Result::Ok({})\n}}\n",
            model.output_node
        ));
    }
    if out[body_start..].contains("__bl_clock!()") {
        // The macro keeps the decision's clock visible even inside a loop
        // or a knowledge body that binds the same local name.
        let clock = fresh_binding(&env, "__bl_temporal_clock");
        out.insert_str(
            body_start,
            &format!("let {clock} = ::chrono::Local::now();\nmacro_rules! __bl_clock {{ () => {{ {clock}.clone() }} }}\n"),
        );
    }
}
