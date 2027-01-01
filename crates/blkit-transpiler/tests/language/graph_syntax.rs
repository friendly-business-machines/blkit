use blkit::{graph::PeerKind, parse, transpile_diagnostic, validate};
use blkit_transpiler as blkit;

#[test]
fn parses_peer_flows_bindings_and_retry_policy() {
    let source = include_str!("../../../../tools/dev-harness/examples/graph.bl").replace(
        "process decide {",
        "process decide { retry max_retries 3 retry_for \"10m\" retry_delay \"1s\" backoff exponential;",
    );
    let program = parse(&source).unwrap();
    let process = program
        .processes
        .iter()
        .find(|p| p.name == "decide")
        .unwrap();
    let graph = process.source_graph.as_ref().unwrap();
    assert_eq!(graph.flows.len(), 2);
    assert_eq!(graph.bindings.len(), 2);
    assert_eq!(graph.flows[0], ("start".into(), "review_order".into()));
    let retry = process.retry.as_ref().unwrap();
    assert_eq!(retry.max_retries, 3);
    assert_eq!(retry.retry_for.as_secs(), 600);
    assert_eq!(retry.retry_delay.as_secs(), 1);
    validate(&program).unwrap();
}

#[test]
fn retry_duration_errors_locate_each_original_quoted_token() {
    for (field, invalid) in [("retry_for", "\"bogus\""), ("retry_delay", "\"bogus\"")] {
        let source = format!(
            "namespace demo; version \"1\";\n# café\nprocess route {{ retry max_retries 1 retry_for {} retry_delay {} backoff exponential; }}",
            if field == "retry_for" {
                invalid
            } else {
                "\"1s\""
            },
            if field == "retry_delay" {
                invalid
            } else {
                "\"1s\""
            }
        );
        let error = transpile_diagnostic(&source, "route.bl").unwrap_err();
        let start = source.find(invalid).unwrap();
        assert!(error.message.contains("invalid retry duration"), "{error}");
        assert_eq!(error.source_name, "route.bl");
        assert_eq!(
            error.span,
            Some(start..start + invalid.len()),
            "{field}: {error}"
        );
    }
}

#[test]
fn repeat_max_duration_errors_locate_original_quoted_token() {
    for invalid in ["\"bogus\"", "\"0s\"", "\"9223372036854776s\""] {
        let source = format!(
            "namespace demo; version \"1\";\n# café\nprocess route {{ repeat_post work while true max_duration {invalid}; }}"
        );
        let error = transpile_diagnostic(&source, "route.bl").unwrap_err();
        let start = source.find(invalid).unwrap();
        assert_eq!(error.source_name, "route.bl");
        assert_eq!(error.span, Some(start..start + invalid.len()), "{error}");
        assert!(
            error.message.contains(if invalid == "\"bogus\"" {
                "invalid retry duration"
            } else {
                "max_duration must be positive and fit milliseconds"
            }),
            "{error}"
        );
    }
}

#[test]
fn decision_task_ports_are_checked_against_bindings() {
    let source = include_str!("../../../../examples/minimal.bl");
    validate(&parse(source).unwrap()).unwrap();
    let invalid = source.replace(
        "decision_task calculate {\n  input amount: Number;",
        "decision_task calculate {\n  input amount: String;",
    );
    assert!(
        validate(&parse(&invalid).unwrap())
            .unwrap_err()
            .contains("type mismatch")
    );
}

#[test]
fn parses_labeled_and_conditional_gateway_flows() {
    let program = parse(include_str!(
        "../../../../tools/dev-harness/examples/graph.bl"
    ))
    .unwrap();
    let parallel = program
        .processes
        .iter()
        .find(|p| p.name == "parallel")
        .unwrap()
        .source_graph
        .as_ref()
        .unwrap();
    assert_eq!(parallel.routes[0].label.as_deref(), Some("left"));
    assert_eq!(parallel.routes[1].label.as_deref(), Some("right"));
    let offers = program
        .processes
        .iter()
        .find(|p| p.name == "offers")
        .unwrap()
        .source_graph
        .as_ref()
        .unwrap();
    assert!(offers.routes.iter().any(|route| route.condition.is_some()));
    assert!(offers.routes.iter().any(|route| route.fallback));
    validate(&program).unwrap();
}

#[test]
fn parses_subprocess_and_distinct_outcome_routes() {
    let program = parse(include_str!("../../../../examples/subprocess.bl")).unwrap();
    assert!(program.peer_nodes.iter().any(|node| {
        node.name == "called"
            && matches!(&node.kind, PeerKind::Subprocess { process, .. } if process == "child")
    }));
    let graph = program
        .processes
        .iter()
        .find(|p| p.name == "parent")
        .unwrap()
        .source_graph
        .as_ref()
        .unwrap();
    for outcome in ["error", "cancel", "terminate"] {
        assert!(
            graph
                .routes
                .iter()
                .any(|route| route.outcome.as_deref() == Some(outcome))
        );
    }
    validate(&program).unwrap();
}

#[test]
fn documented_graphs_use_braced_peer_references() {
    for source in [
        include_str!("../../../../tools/dev-harness/examples/graph.bl"),
        include_str!("../../../../examples/approve.bl"),
        include_str!("../../../../examples/pricing.bl"),
    ] {
        let program = parse(source).unwrap();
        validate(&program).unwrap();
        assert!(
            program
                .processes
                .iter()
                .all(|process| process.source_graph.is_some())
        );
    }
}

#[test]
fn conditional_gateway_requires_fallback_and_valid_condition() {
    let source = include_str!("../../../../tools/dev-harness/examples/graph.bl");
    let missing = source.replace(
        "flow offer_fork -> fallback else;",
        "flow offer_fork -> fallback when start.total > 5000;",
    );
    assert!(
        validate(&parse(&missing).unwrap())
            .unwrap_err()
            .contains("else")
    );
    let invalid = source.replace(
        "flow offer_fork -> left when start.total > 500;",
        "flow offer_fork -> left when start.total >;",
    );
    assert!(parse(&invalid).is_err());
}

#[test]
fn graph_ast_preserves_peer_flow_route_and_binding_order() {
    use blkit::expr::Expr;

    let source = r##"namespace demo; version "v;#1";
# comment before declarations
start_event start { output first: Number; output second: Number; }
xor_split fork {}
end_event left { input first: Number; }
end_event right { input second: Number; }
process run {
  flow start -> fork;
  flow fork -> right when start.second > 0;
  flow fork -> left else;
  bind start.second -> right.second;
  bind start.first -> left.first;
}"##;
    let program = parse(source).unwrap();
    assert_eq!(
        program
            .peer_nodes
            .iter()
            .map(|peer| peer.name.as_str())
            .collect::<Vec<_>>(),
        ["start", "fork", "left", "right"]
    );
    let PeerKind::Start { outputs } = &program.peer_nodes[0].kind else {
        panic!("expected start")
    };
    assert_eq!(
        outputs
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    let graph = program.processes[0].source_graph.as_ref().unwrap();
    assert_eq!(
        graph.flows,
        [
            ("start".into(), "fork".into()),
            ("fork".into(), "right".into()),
            ("fork".into(), "left".into())
        ]
    );
    assert_eq!(
        graph
            .routes
            .iter()
            .map(|route| (route.target.as_str(), route.fallback))
            .collect::<Vec<_>>(),
        [("right", false), ("left", true)]
    );
    assert!(matches!(&graph.routes[0].condition, Some(Expr::Binary(_, op, _)) if op == ">"));
    assert_eq!(
        graph
            .bindings
            .iter()
            .map(|binding| (binding.output.as_str(), binding.input.as_str()))
            .collect::<Vec<_>>(),
        [("second", "second"), ("first", "first")]
    );
}

#[test]
fn repeat_bound_keyword_inside_quoted_condition_is_not_a_delimiter() {
    use blkit::expr::Expr;

    let source = r#"namespace demo; version "1";
process run { repeat_post work while " max_iterations " == " max_iterations " max_iterations 3; }"#;
    let program = parse(source).unwrap();
    let repetition = &program.processes[0]
        .source_graph
        .as_ref()
        .unwrap()
        .repetitions[0];
    assert_eq!(repetition.max_iterations, Some(3));
    assert!(
        matches!(&repetition.condition, Expr::Binary(left, op, right)
        if op == "==" && matches!(left.as_ref(), Expr::String(value) if value == " max_iterations ")
        && matches!(right.as_ref(), Expr::String(value) if value == " max_iterations "))
    );
}

#[test]
fn graph_port_and_edge_spacing_remains_part_of_the_existing_grammar() {
    let source = r#"namespace demo; version "1";
start_event start { output value: Number; }
end_event done { input value: Number; }
process run { flow start -> done; bind start.value -> done.value; }"#;
    for broken in [
        source.replace("output value: Number", "output value:Number"),
        source.replace("flow start -> done", "flow start->done"),
        source.replace(
            "bind start.value -> done.value",
            "bind start.value->done.value",
        ),
        source.replace(
            "bind start.value -> done.value",
            "bind start .value -> done.value",
        ),
    ] {
        assert!(parse(&broken).is_err(), "accepted: {broken}");
    }
}

#[test]
fn decision_assignment_spacing_remains_part_of_the_existing_grammar() {
    let source = r#"namespace demo; version "1";
decision_task check { input amount: Number; output result: Number = value;
literal_expression value { output result: Number; expression amount; } }"#;
    for broken in [
        source.replace("Number = value", "Number=value"),
        source.replace("Number = value", "Number = value .result"),
        source.replace("output result: Number", "output result:Number"),
    ] {
        assert!(parse(&broken).is_err(), "accepted: {broken}");
    }
}

#[test]
fn table_rule_arrow_requires_existing_spaces() {
    let source = r#"namespace demo; version "1";
decision_task check { input amount: Number; output result: Number = table;
decision_table table { output result: Number; policy FIRST;
input value: Number = amount; output result: Number; rule value > 0 -> 1; default 0; } }"#;
    parse(source).unwrap();
    assert!(parse(&source.replace("value > 0 -> 1", "value > 0->1")).is_err());
}

#[test]
fn process_statements_require_complete_delimiters_and_reject_inline_comments() {
    let source = r##"namespace demo; version "1";
start_event start { output value: Number; }
end_event done { input value: Number; }
process run { flow start -> done; bind start.value -> done.value; }"##;
    parse(source).unwrap();
    for broken in [
        source.replace("flow start -> done;", "flow start -> done"),
        source.replace(
            "bind start.value -> done.value;",
            "bind start.value -> done.value",
        ),
        source.replace("done.value; }", "done.value;"),
        source.replace("flow start -> done;", "flow start -> done; # inline"),
        source.replace(
            "bind start.value -> done.value;",
            "bind start.value -> done.value; # inline",
        ),
    ] {
        assert!(parse(&broken).is_err(), "accepted: {broken}");
    }
}

#[test]
fn input_request_parses_literal_prompt_and_typed_response_ports() {
    let source = r#"namespace requests; version "1";
Order = {total: Number};
start_event start {}
input_request review { prompt "Approve this order?"; output approved: Bool; output order: Order; }
end_event done { input approved: Bool; }
process run { flow start -> review; flow review -> done; bind review.approved -> done.approved; }"#;
    let program = parse(source).unwrap();
    let review = program
        .peer_nodes
        .iter()
        .find(|node| node.name == "review")
        .unwrap();
    let PeerKind::InputRequest { prompt, outputs } = &review.kind else {
        panic!("expected input request");
    };
    assert_eq!(prompt, "Approve this order?");
    assert_eq!(outputs.len(), 2);
    assert_eq!(outputs[0].0, "approved");
    assert_eq!(outputs[0].1.to_string(), "Bool");
    assert_eq!(outputs[1].1.to_string(), "Order");
    validate(&program).unwrap();
    let escaped = parse(&source.replace("Approve this order?", r"Approve\tthis order?")).unwrap();
    let PeerKind::InputRequest { prompt, .. } = &escaped
        .peer_nodes
        .iter()
        .find(|node| node.name == "review")
        .unwrap()
        .kind
    else {
        panic!("expected input request");
    };
    assert_eq!(prompt, r"Approve\tthis order?");
}

#[test]
fn input_request_declaration_errors_identify_the_named_request() {
    let source = r#"namespace requests; version "1";
input_request first { prompt "First?"; output yes: Bool; }
input_request second { prompt "Second?"; output yes: Bool; }"#;
    for (bad, reason) in [
        ("prompt \"Second?\";", "requires an output"),
        ("output yes: Bool;", "requires prompt"),
        (
            "prompt \"Second?\"; prompt \"Again?\"; output yes: Bool;",
            "duplicate input_request prompt",
        ),
        (
            "prompt \"Second?\"; output yes: Bool; output yes: Bool;",
            "duplicate input_request port",
        ),
        ("prompt \"\"; output yes: Bool;", "prompt must be nonempty"),
    ] {
        let broken = source.replace("prompt \"Second?\"; output yes: Bool;", bad);
        let error = transpile_diagnostic(&broken, "requests.bl").unwrap_err();
        assert_eq!(error.source_name, "requests.bl");
        assert!(error.message.contains("second"), "{bad}: {error}");
        assert!(error.message.contains(reason), "{bad}: {error}");
    }
}

#[test]
fn input_request_rejects_malformed_statements_and_missing_parts() {
    let source = "namespace requests; version \"1\"; input_request review { prompt \"Approve?\"; output approved: Bool; }";
    for (bad, expected) in [
        ("prompt \"\";", "prompt"),
        ("prompt \"   \";", "prompt"),
        ("output approved: Bool;", "prompt"),
        ("prompt \"Approve?\";", "output"),
        ("prompt \"Again?\";", "prompt"),
        ("output approved: Bool; output approved: Bool;", "duplicate"),
        (
            "input value: Bool;",
            "invalid or duplicate input_request port",
        ),
        ("duration \"1m\";", "invalid input_request statement"),
    ] {
        let altered = match bad {
            "prompt \"\";" | "prompt \"   \";" => source.replace("prompt \"Approve?\";", bad),
            "output approved: Bool;" => source.replace("prompt \"Approve?\"; ", ""),
            "prompt \"Approve?\";" => source.replace("output approved: Bool; ", ""),
            "prompt \"Again?\";" => source.replace(
                "prompt \"Approve?\";",
                "prompt \"Approve?\"; prompt \"Again?\";",
            ),
            "output approved: Bool; output approved: Bool;" => {
                source.replace("output approved: Bool;", bad)
            }
            _ => source.replace("output approved: Bool;", bad),
        };
        let error = parse(&altered).unwrap_err();
        assert!(error.contains(expected), "{bad}: {error}");
    }
    for malformed in [
        "prompt name;",
        "prompt 5;",
        "output approved Bool;",
        "output : Bool;",
    ] {
        let altered = source.replace("prompt \"Approve?\";", malformed);
        assert!(parse(&altered).is_err(), "accepted {malformed}");
    }
}

#[test]
fn http_shipping_post_and_get() {
    for source in [
        include_str!("../../../../examples/shipping_quote.bl"),
        r#"namespace shipping; version "1";
        http_service carrier {}
        start_event start { output postcode: String; }
        http_request lookup {
            input postcode: String; method GET; service carrier; path "/zones";
            query { "postal code": postcode }
            output zone: String;
        }
        end_event done { input zone: String; }
        process locate {
            flow start -> lookup; bind start.postcode -> lookup.postcode;
            flow lookup -> done; bind lookup.zone -> done.zone;
        }"#,
    ] {
        let program = parse(source).unwrap();
        validate(&program).unwrap();
    }
}

#[test]
fn http_rejects_unsafe_destinations_and_invalid_contracts_at_source() {
    let source = include_str!("../../../../examples/shipping_quote.bl");
    for (before, after) in [
        ("service carrier;", "service other;"),
        ("service carrier;", "service Carrier;"),
        ("service carrier;", r#"url "https://carrier";"#),
        ("auth bearer;", "auth bearer; auth bearer;"),
        ("auth bearer;", r#"token "inline";"#),
        ("http_service carrier", "http_service _carrier"),
        ("auth bearer; }", "} http_service carrier {"),
        ("method POST;", "method PUT;"),
        ("method POST;", "method GET;"),
        ("method POST;", "method POST; method POST;"),
        ("path \"/quotes\";", ""),
        ("timeout \"5s\";", "timeout \"0s\";"),
        ("timeout \"5s\";", "timeout 0;"),
        ("retry_delay \"1s\"", "retry_delay \"0s\""),
        ("max_retries 2", "max_retries x"),
        ("idempotency provider;", ""),
        ("output quote: ShippingQuote;", ""),
        ("output quote:", "output status:"),
        ("output quote:", "output second: Number; output quote:"),
        ("currency: String", "currency: List<Date>"),
        ("destination: postcode", "destination: missing"),
        ("destination: postcode", "destination: postcode + 1"),
        ("destination: postcode", "weight: postcode"),
        ("body { destination: postcode, weight: weight }", ""),
    ] {
        assert!(source.contains(before));
        let error = transpile_diagnostic(&source.replace(before, after), "http.bl").unwrap_err();
        assert_eq!(error.source_name, "http.bl", "{before} {error}");
        assert!(error.span.is_some(), "{after} {error}");
    }
    for path in [
        "",
        "//host",
        "/a//b",
        "/a/",
        "/..",
        "/a/./b",
        "/%2e",
        "/a?b",
        "/a#b",
        "/{id}",
        "https://host",
        "/a\\b",
    ] {
        assert!(parse(&source.replace("/quotes", path)).is_err(), "{path}");
    }
    for ports in [
        "input price: Number; output price: Number;",
        "output price: Number; input price: Number;",
    ] {
        let duplicate = format!(
            r#"namespace test; version "1";
            http_service carrier {{}}
            http_request lookup {{ method GET; service carrier; path "/"; {ports} }}"#
        );
        assert!(parse(&duplicate).is_err(), "{ports}");
    }
    for ty in ["List<Number>", "Number?", "DateTime"] {
        let invalid = format!(
            r#"namespace test; version "1";
        http_service carrier {{}}
        http_request lookup {{ method GET; service carrier; path "/"; input value: {ty}; query {{ key: value }} output reply: Bool; }}"#
        );
        assert!(
            transpile_diagnostic(&invalid, "bad.bl")
                .unwrap_err()
                .message
                .contains("non-null scalar")
        );
    }
}

#[test]
fn http_services_resolve_within_project_scope_only() {
    use blkit::project::Project;
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    write(
        "blkit.toml",
        "[project]\nname='quotes'\nblkit='0.1.0'\nbuild_target='crate'",
    );
    let source = include_str!("../../../../examples/shipping_quote.bl");
    write(
        "process.bl",
        &source.replace("http_service carrier { auth bearer; }", ""),
    );
    let service = r#"namespace shipping; version "1"; http_service carrier { auth bearer; }"#;
    write("service.bl", service);
    write(
        "zones.bl",
        r#"namespace shipping; version "1";
        http_request zones { method GET; service carrier; path "/zones"; output zones: List<String>; }"#,
    );
    let project = || Project::load(dir.path()).unwrap().programs();
    assert_eq!(project().unwrap()[0].peer_nodes.len(), 6);
    write("service.bl", &service.replace('1', "2"));
    assert!(project().unwrap_err().contains("unknown HTTP service"));
    write("service.bl", service);
    write("again.bl", service);
    assert!(project().unwrap_err().contains("duplicate"));
    write(
        "again.bl",
        &service.replace('1', "2").replace("auth bearer;", ""),
    );
    assert!(
        project()
            .unwrap_err()
            .contains("conflicting HTTP authentication")
    );
}

const AI: &str = r#"namespace demo; version "1";
ai_service analysis_service {}
ai_task analyse {
    service analysis_service;
    input criteria: String;
    prompt "Check supplied criteria.";
    output analysis: Bool;
}"#;

#[test]
fn ai_task_contracts_and_service_scope() {
    let with_file = AI.replace(
        "output analysis: Bool;",
        r#"
        input document: Attachment;
        timeout "45s";
        output analysis: String;
        output report: Attachment from analysis as markdown;"#,
    );
    for source in [AI, &with_file] {
        validate(&parse(source).unwrap()).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, body: &str| std::fs::write(dir.path().join(name), body).unwrap();
    write(
        "blkit.toml",
        "[project]\nname='analysis'\nblkit='0.1.0'\nbuild_target='crate'",
    );
    let service = "ai_service analysis_service {}";
    write("a.bl", &AI.replace(service, ""));
    let programs = || {
        blkit::project::Project::load(dir.path())
            .unwrap()
            .programs()
    };
    assert!(programs().unwrap_err().contains("unknown AI service"));
    write(
        "b.bl",
        r#"namespace demo; version "2"; ai_service analysis_service {}"#,
    );
    assert!(programs().unwrap_err().contains("unknown AI service"));
    let declaration = r#"namespace demo; version "1"; ai_service analysis_service {}"#;
    write("b.bl", declaration);
    assert_eq!(programs().unwrap().len(), 1);
    write("c.bl", declaration);
    assert!(programs().unwrap_err().contains("duplicate"));
}

#[test]
fn ai_invalid_contracts_have_locations() {
    for (before, after) in [
        ("service analysis_service;", "service missing;"),
        (
            "ai_service analysis_service {}",
            "ai_service analysis_service {} ai_service analysis_service {}",
        ),
        ("ai_service analysis_service {}", "ai_service Bad {}"),
        ("ai_task analyse", "ai_task analysis_service"),
        (
            "service analysis_service;",
            "service analysis_service; model x;",
        ),
        (
            "service analysis_service;",
            "service analysis_service; tools all;",
        ),
        (
            "service analysis_service;",
            "service analysis_service; retry 1;",
        ),
        (
            "service analysis_service;",
            r#"service analysis_service; timeout "0s";"#,
        ),
        ("input criteria: String;", ""),
        (
            "input criteria: String;",
            "input criteria: String; input criteria: String;",
        ),
        ("input criteria: String;", "input criteria: Date;"),
        ("output analysis: Bool;", "output reason: String;"),
        (
            "output analysis: Bool;",
            "output first: Bool; output second: Bool;",
        ),
        (r#"prompt "Check supplied criteria.";"#, r#"prompt "   ";"#),
        (r#"prompt "Check supplied criteria.";"#, "prompt criteria;"),
        (r#"prompt "Check supplied criteria.";"#, ""),
    ] {
        let source = AI.replace(before, after);
        assert_ne!(AI, source);
        let error = transpile_diagnostic(&source, "analysis.bl").unwrap_err();
        assert!(error.span.is_some(), "{after}: {error}");
    }
}

#[test]
fn boundary_declarations_and_qualified_flow_sources() {
    let source = r#"namespace events; version "1";
        boundary_condition early { attached_to ask; interrupting true; when start.stop; }
        boundary_timer late { duration "1m"; attached_to ask; interrupting false; }
        boundary_timer late { attached_to wait; interrupting true; duration "2m"; }
        boundary_error failed { attached_to call; when reason == "rejected"; }
        boundary_end notified {}
        process run {
            flow ask.early -> done;
            flow ask.late -> notified;
            flow wait.late -> done;
            flow call.failed -> done;
        }"#;
    let program = parse(source).unwrap();
    let graph = program.processes[0].source_graph.as_ref().unwrap();
    assert_eq!(graph.flows[0], ("ask".into(), "done".into()));
    assert_eq!(graph.flows.len(), 4);
    for invalid in [
        "ask.",
        ".early",
        "ask.early.more",
        "ask .early",
        "ask. early",
    ] {
        assert!(
            parse(&source.replace("ask.early", invalid)).is_err(),
            "{invalid}"
        );
    }
    for invalid in ["when true", "else", "as first", "on error"] {
        assert!(
            parse(&source.replace(
                "ask.early -> done;",
                &format!("ask.early -> done {invalid};")
            ))
            .is_err()
        );
    }
}

#[test]
fn boundary_project_resolution_is_independent_of_file_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = blkit::project::Project {
        root: dir.path().into(),
        name: "demo".into(),
        build_target: "library".into(),
        persistence: None,
        sources: vec![],
        dependencies: Default::default(),
    };
    for (i, body) in [
        r#"start_event start { output stop: Bool; }
           pause_for first { duration "2s"; }
           pause_for second { duration "2s"; }
           cancel_event done {}
           process run { flow start -> first; flow first -> second; flow second -> done;
               flow first.skip -> done; flow second.skip -> done; }"#,
        "boundary_condition skip { attached_to first; interrupting true; when start.stop; }",
        r#"boundary_timer skip { attached_to second; interrupting true; duration "1s"; }"#,
    ]
    .iter()
    .enumerate()
    {
        let path = dir.path().join(format!("{i}.bl"));
        std::fs::write(&path, format!("namespace events; version \"1\"; {body}")).unwrap();
        project.sources.push(path);
    }
    assert_eq!(project.programs().unwrap().len(), 1);
    project.sources.reverse();
    assert_eq!(project.programs().unwrap().len(), 1);
    project.sources.push(project.sources[0].clone());
    assert!(project.programs().is_err());
}

#[test]
fn boundary_reference_examples() {
    for source in [
        include_str!("../../../../examples/boundary.bl"),
        include_str!("../../../../examples/boundary-events/concurrent.bl"),
    ] {
        validate(&parse(source).unwrap()).unwrap();
    }
}
