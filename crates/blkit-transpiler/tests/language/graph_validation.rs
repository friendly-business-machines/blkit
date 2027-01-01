use blkit::{
    graph::{Peer, PeerKind},
    parse, transpile, validate,
};
use blkit_transpiler as blkit;

const SIMPLE: &str = r#"namespace routes;
version "1";
start_event start { output amount: Number; }
decision_task echo { input amount: Number; output result: Number = value; literal_expression value { output result: Number; expression amount; } }
end_event done { input result: Number; }
process route {
  flow start -> echo;
  flow echo -> done;
  bind start.amount -> echo.amount;
  bind echo.result -> done.result;
}"#;

const XOR: &str = r#"namespace routes;
version "1";
start_event start { output amount: Number; }
end_event done { input result: Number; }
xor_split gate {}
xor_join chosen { split gate; input value: Number; output result: Number; }
decision_task high { input amount: Number; output result: Number = value; literal_expression value { output result: Number; expression amount; } }
decision_task low { input amount: Number; output result: Number = value; literal_expression value { output result: Number; expression 2; } }
process route {
  flow start -> gate;
  flow gate -> high when start.amount > 10;
  flow gate -> low else;
  flow high -> chosen;
  flow low -> chosen;
  flow chosen -> done;
  bind start.amount -> high.amount;
  bind start.amount -> low.amount;
  bind high.result -> chosen.value;
  bind low.result -> chosen.value;
  bind chosen.result -> done.result;
}"#;

fn reject(source: &str, expected: &str) {
    let error = transpile(source).unwrap_err();
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

#[test]
fn subprocess_outcomes_require_valid_routes_and_typed_bindings() {
    let source = include_str!("../../../../examples/subprocess.bl");
    transpile(source).unwrap();
    reject(
        &source.replace("process child;", "process missing;"),
        "unknown subprocess",
    );
    reject(
        &source.replace(
            "bind start.input -> called.input;",
            "bind start.input -> called.missing;",
        ),
        "unknown binding input",
    );
    reject(
        &source.replace(
            "flow called -> recover_error on error;",
            "flow called -> recover_error on error; flow called -> recover_error on error;",
        ),
        "duplicate",
    );
    reject(
        &source.replace(
            "flow called -> recover_error on error;",
            "flow called -> recover_error on unknown;",
        ),
        "outcome",
    );
}

#[test]
fn subprocess_normal_and_exceptional_outputs_are_exclusive() {
    let source = include_str!("../../../../examples/subprocess.bl");
    let duplicate_error = source.replace(
        "flow called -> recover_error on error;",
        "flow called -> recover_error on error; flow called -> failed on error;",
    );
    reject(&duplicate_error, "duplicate subprocess outcome");
    let duplicate_success = source.replace(
        "flow called -> done;",
        "flow called -> done; flow called -> failed;",
    );
    reject(&duplicate_success, "one success");
    let missing_success = source.replace("flow called -> done;", "");
    reject(&missing_success, "one success");
    let exceptional_output = source.replace(
        "bind start.input -> recover_error.input;",
        "bind called.result -> recover_error.input;",
    );
    reject(&exceptional_output, "unavailable on exceptional route");
}

#[test]
fn subprocess_process_calls_must_be_acyclic() {
    let source = r#"namespace routes; version "1";
start_event start { output amount: Number; }
end_event done { input result: Number; }
subprocess called { process child; input amount: Number; output result: Number; }
process child { flow start -> done; bind start.amount -> done.result; }
process parent { flow start -> called; flow called -> done; bind start.amount -> called.amount; bind called.result -> done.result; }"#;
    transpile(source).unwrap();
    let recursive = source.replace(
        "process child { flow start -> done; bind start.amount -> done.result; }",
        "process child { flow start -> called; flow called -> done; bind start.amount -> called.amount; bind called.result -> done.result; }",
    );
    reject(&recursive, "recursive");
}

#[test]
fn deadlines_require_valid_origin_and_positive_duration() {
    for origin in ["queued", "first_claimed"] {
        let source = SIMPLE.replace(
            "process route {",
            &format!("process route {{ deadline {origin} \"5h\";"),
        );
        transpile(&source).unwrap();
        assert!(
            parse(&source.replace(
                "flow start -> echo;",
                "deadline queued \"5h\"; flow start -> echo;"
            ))
            .is_err()
        );
    }
    for clause in [
        "deadline queued \"0s\";",
        "deadline first_claimed \"nope\";",
        "deadline unknown \"5h\";",
    ] {
        assert!(
            parse(&SIMPLE.replace("process route {", &format!("process route {{ {clause}")))
                .is_err(),
            "{clause}"
        );
    }
    reject(
        &SIMPLE.replace("end_event done", "error_event timeout {} end_event done"),
        "reserved",
    );
}

#[test]
fn cycles_require_deadlines_and_reachable_exit() {
    let source = include_str!("../../../../examples/iteration.bl");
    transpile(source).unwrap();
    reject(&source.replace("deadline queued \"2s\";", ""), "deadline");
    let no_exit = source.replace("flow gate -> stopped else;", "flow gate -> echo else;");
    assert!(transpile(&no_exit).is_err());
    let unavailable = source.replace("when number_start.input > 0", "when echo.result > 0");
    reject(&unavailable, "unavailable");
}

#[test]
fn repetition_and_multi_instance_require_typed_bounded_inputs() {
    let source = include_str!("../../../../examples/iteration.bl");
    reject(
        &source.replace(
            "done { input result: List<Number>;",
            "done { input result: Number;",
        ),
        "binding type mismatch",
    );
    for property in [
        "repeat_post echo while echo.result < 3 max_iterations 0;",
        "repeat_pre echo while echo.result < 3 max_iterations 3;",
        "repeat_post echo while echo.result < 3;",
        "repeat_post echo while echo.result < 3 max_duration \"0s\";",
    ] {
        let invalid = source.replace(
            "deadline queued \"2s\";",
            &format!("deadline queued \"2s\"; {property}"),
        );
        assert!(transpile(&invalid).is_err(), "accepted: {property}");
    }
    assert!(
        parse(&source.replace(
            "multi_instance echo each list_start.values parallel;",
            "multi_instance echo each list_start.values random;"
        ))
        .is_err()
    );
    reject(
        &source.replace("output values: List<Number>;", "output values: List<Bool>;"),
        "type mismatch",
    );
}

#[test]
fn bindings_check_types_and_route_availability() {
    transpile(XOR).unwrap();
    reject(
        &XOR.replace("when start.amount > 10", "when start.amount"),
        "Bool",
    );
    reject(
        &XOR.replace("when start.amount > 10", "when high.result > 10"),
        "unavailable",
    );
    reject(
        &XOR.replace(
            "bind chosen.result -> done.result;",
            "bind high.result -> done.result;",
        ),
        "unavailable",
    );
    reject(
        &XOR.replace("input result: Number; }", "input result: Bool; }"),
        "type mismatch",
    );
    reject(
        &XOR.replace(
            "bind low.result -> chosen.value;",
            "bind high.result -> chosen.value;",
        ),
        "one binding per incoming branch",
    );
}

#[test]
fn gateway_splits_and_joins_validate_branch_shape() {
    let source = include_str!("../../../../tools/dev-harness/examples/graph.bl");
    transpile(source).unwrap();
    reject(
        &source.replace(
            "flow parallel_fork -> right as right;",
            "flow parallel_fork -> right as left;",
        ),
        "branch",
    );
    reject(
        &source.replace(
            "Pair = {left: Number, right: Number};",
            "Pair = {left: Number, right: Bool};",
        ),
        "shape mismatch",
    );
    reject(
        &source.replace(
            "flow offer_fork -> fallback else;",
            "flow offer_fork -> fallback when start.total > 5000;",
        ),
        "else",
    );
    reject(
        &XOR.replace("flow low -> chosen;", "flow low -> done;"),
        "join",
    );
    reject(
        &XOR.replace(
            "xor_join chosen { split gate;",
            "or_join chosen { split gate;",
        ),
        "split",
    );
}

#[test]
fn ordinary_nodes_cannot_fork_or_merge_without_gateways() {
    let fork = SIMPLE
        .replace(
            "flow echo -> done;",
            "flow echo -> done; flow echo -> failure;",
        )
        .replace("end_event done", "error_event failure {} end_event done");
    reject(&fork, "split");
    reject(&SIMPLE.replace("flow echo -> done;", ""), "end event");
    let bad_condition = SIMPLE.replace("flow start -> echo;", "flow start -> echo else;");
    assert!(transpile(&bad_condition).is_err());
}

#[test]
fn graph_rejects_missing_duplicate_unreachable_and_invalid_nodes() {
    transpile(SIMPLE).unwrap();
    reject(
        &SIMPLE.replace("flow start -> echo;", "flow start -> absent;"),
        "unknown",
    );
    reject(
        &SIMPLE.replace(
            "process route {",
            "start_event start { output amount: Number; } process route {",
        ),
        "duplicate",
    );
    let disconnected = SIMPLE.replace("flow start -> echo;", "flow echo -> done;");
    assert!(transpile(&disconnected).is_err());
    let wrong_port = SIMPLE.replace(
        "bind start.amount -> echo.amount;",
        "bind start.amount -> echo.missing;",
    );
    reject(&wrong_port, "unknown binding input");
}

#[test]
fn exceptional_terminals_reject_payloads_but_need_no_normal_end() {
    for kind in ["error", "cancel", "terminate"] {
        let declaration = format!("{kind}_event failed {{}}");
        let source = SIMPLE
            .replace("end_event done { input result: Number; }", &declaration)
            .replace("flow echo -> done;", "flow echo -> failed;")
            .replace("bind echo.result -> done.result;", "");
        transpile(&source).unwrap();
        reject(
            &source.replace(
                &declaration,
                &format!("{kind}_event failed {{ input result: Number; }}"),
            ),
            "terminal",
        );
        reject(
            &source.replace("flow echo -> failed;", "flow echo -> failed on error;"),
            "subprocess",
        );
    }
}

#[test]
fn validation_rejects_programmatically_invalid_peer_kinds() {
    let mut program = parse(SIMPLE).unwrap();
    program.peer_nodes.push(Peer {
        name: "invalid".into(),
        kind: PeerKind::Terminal { kind: "NoSuch" },
    });
    assert!(validate(&program).unwrap_err().contains("terminal kind"));
    program.peer_nodes.pop();
    program.peer_nodes.push(Peer {
        name: "invalid".into(),
        kind: PeerKind::Split { kind: "NoSuch" },
    });
    assert!(validate(&program).unwrap_err().contains("gateway kind"));
}

#[test]
fn legacy_graph_forms_are_not_accepted() {
    for invalid in [
        SIMPLE.replace(
            "flow start -> echo;",
            "node work = task echo(start.amount);",
        ),
        SIMPLE.replace("flow start -> echo;", "link start -> echo;"),
        SIMPLE.replace("flow echo -> done;", "return echo.result;"),
    ] {
        assert!(parse(&invalid).is_err(), "accepted legacy graph: {invalid}");
    }
    validate(&parse(SIMPLE).unwrap()).unwrap();
}

const REQUEST: &str = r#"namespace requests; version "1";
Order = {total: Number};
start_event start {}
input_request review { prompt "Approve?"; output approved: Bool; output order: Order; }
end_event done { input approved: Bool; }
process run { flow start -> review; flow review -> done; bind review.approved -> done.approved; }"#;

#[test]
fn input_request_response_requires_a_reachable_typed_binding() {
    validate(&parse(REQUEST).unwrap()).unwrap();
    reject(
        &REQUEST.replace("input approved: Bool;", "input approved: Number;"),
        "type mismatch",
    );
    reject(
        &REQUEST.replace(
            "review.approved -> done.approved",
            "review.unknown -> done.approved",
        ),
        "unknown binding output",
    );
    reject(
        &REQUEST.replace("bind review.approved -> done.approved;", ""),
        "missing binding",
    );
    reject(
        &REQUEST.replace(
            "bind review.approved -> done.approved;",
            "bind review.approved -> done.approved; bind review.approved -> done.approved;",
        ),
        "ambiguous binding",
    );
    reject(
        &REQUEST.replace("output order: Order;", "output order: Missing;"),
        "unknown type",
    );
    reject(
        &REQUEST.replace("output order: Order;", "output order: Option<Bool>;"),
        "unsupported type",
    );
}

#[test]
fn input_request_outputs_reject_process_names_as_types() {
    for invalid in ["run", "List<run>"] {
        let source = REQUEST.replace("output order: Order;", &format!("output order: {invalid};"));
        let error = validate(&parse(&source).unwrap()).unwrap_err();
        assert!(error.contains("unknown type: run"), "{invalid}: {error}");
    }
}

#[test]
fn input_request_outputs_reject_unresolved_named_dictionary_fields() {
    let nested = REQUEST
        .replace(
            "Order = {total: Number};",
            "Order = {details: List<Detail>}; Detail = {bad: run};",
        )
        .replace("output order: Order;", "output order: List<Order>;");
    let error = validate(&parse(&nested).unwrap()).unwrap_err();
    assert!(error.contains("unknown type: run"), "{error}");
}

#[test]
fn input_request_rejects_unparameterized_dictionary_entry_at_any_depth() {
    for source in [
        REQUEST.replace("output order: Order;", "output order: DictionaryEntry;"),
        REQUEST.replace(
            "Order = {total: Number};",
            "Order = {total: DictionaryEntry};",
        ),
        REQUEST.replace(
            "Order = {total: Number};",
            "Order = {total: List<DictionaryEntry>};",
        ),
    ] {
        reject(&source, "DictionaryEntry requires a type argument");
    }
    validate(
        &parse(&REQUEST.replace(
            "output order: Order;",
            "output order: DictionaryEntry<Number>;",
        ))
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn input_request_outputs_allow_list_recursive_dictionary_shapes() {
    let source = REQUEST.replace(
        "Order = {total: Number};",
        "Order = {children: List<Order>};",
    );
    validate(&parse(&source).unwrap()).unwrap();
}

#[test]
fn input_request_response_is_not_available_before_request_flow() {
    let early = REQUEST.replace("input_request review", "decision_task early { input flag: Bool; output result: Bool = value; literal_expression value { output result: Bool; expression flag; } } input_request review")
        .replace("flow start -> review;", "flow start -> early; flow early -> review;")
        .replace("bind review.approved -> done.approved;", "bind review.approved -> early.flag; bind review.approved -> done.approved;");
    reject(&early, "unavailable");
    let early_route = r#"namespace requests; version "1";
start_event start {}
xor_split gate {}
input_request review { prompt "Approve?"; output approved: Bool; }
end_event done {}
process run {
  flow start -> gate;
  flow gate -> review when review.approved;
  flow gate -> done else;
  flow review -> done;
}"#;
    reject(early_route, "unavailable");
}

#[test]
fn decision_bindings_pass_rust_values_directly() {
    let rust =
        blkit_transpiler::transpile(include_str!("../../../../examples/minimal.bl")).unwrap();
    let task = rust
        .split("GraphNodeKind::Task(")
        .nth(1)
        .unwrap()
        .split("GraphNode {")
        .next()
        .unwrap();
    assert!(task.contains("calculate("));
    assert!(!task.contains("serde_json"), "{task}");
}

#[test]
fn typed_graph_names_cannot_collide_with_user_declarations() {
    let collision = include_str!("../../../../examples/minimal.bl")
        .replace("calculate", "__bl_required_nullable");
    assert!(
        transpile(&collision)
            .unwrap_err()
            .contains("reserved generated name")
    );
    for name in [
        "__BlFields",
        "__BlData",
        "__BlValue",
        "__BlStart_start",
        "__BlPort",
        "__BlTask_echo",
    ] {
        let source = SIMPLE.replace(
            "start_event",
            &format!("{name} = {{id: Number}}; start_event"),
        );
        assert!(
            transpile(&source)
                .unwrap_err()
                .contains("reserved generated name"),
            "{name}"
        );
    }
}

#[test]
fn repetition_initializers_cannot_read_the_uninitialized_output() {
    let valid = SIMPLE.replace(
        "process route {",
        "process route { repeat_pre echo while echo.result < 3 initial start.amount max_iterations 2;",
    );
    transpile(&valid).unwrap();
    reject(
        &valid.replace("initial start.amount", "initial echo.result"),
        "echo.result unavailable at echo",
    );
}

#[test]
fn batch_sources_cannot_read_the_uncollected_result() {
    let batch = include_str!("../../../../examples/iteration.bl");
    reject(
        &batch.replace("each list_start.values", "each echo.result"),
        "echo.result unavailable at echo",
    );
}

#[test]
fn exceptional_children_do_not_supply_guards_loops_bindings_or_batches() {
    let source = r#"namespace outcomes; version "1";
start_event start { output amount: Number; output items: List<Number>; }
end_event done { input result: Number; }
error_event failed {}
terminate_event stopped {}
pause_for wait { duration "1ms"; }
xor_split check {}
subprocess child_call { process child; input amount: Number; input items: List<Number>; output result: Number; }
decision_task recover { input amount: Number; output result: Number = value; literal_expression value { output result: Number; expression amount; } }
process child { flow start -> done; bind start.amount -> done.result; }
process parent {
  flow start -> child_call;
  flow child_call -> done;
  flow child_call -> wait on OUTCOME;
  flow wait -> recover;
  flow recover -> check;
  flow check -> failed when start.amount > 0;
  flow check -> stopped else;
  bind start.amount -> child_call.amount;
  bind start.items -> child_call.items;
  bind child_call.result -> done.result;
  bind start.amount -> recover.amount;
}"#;
    for outcome in ["error", "cancel", "terminate"] {
        let valid = source.replace("OUTCOME", outcome);
        transpile(&valid).unwrap();
        reject(
            &valid.replace("when start.amount", "when child_call.result"),
            "child_call.result unavailable at check",
        );
        for repeat in [
            "repeat_pre recover while recover.result > 1 initial child_call.result max_iterations 2;",
            "repeat_post recover while child_call.result > 1 max_iterations 2;",
        ] {
            reject(
                &valid.replace("process parent {", &format!("process parent {{ {repeat}")),
                "child_call.result unavailable at recover",
            );
        }
        let batch = valid
            .replace(
                "process parent {",
                "process parent { multi_instance recover each start.items parallel;",
            )
            .replace(
                "bind start.amount -> recover.amount",
                "bind start.items -> recover.amount",
            );
        transpile(&batch).unwrap();
        reject(
            &batch.replace("each start.items", "each [child_call.result]"),
            "child_call.result unavailable at recover",
        );
        reject(
            &valid.replace(
                "bind start.amount -> recover.amount",
                "bind child_call.result -> recover.amount",
            ),
            "unavailable on exceptional route",
        );
    }
}

#[test]
fn successful_retry_reestablishes_the_child_result() {
    let valid = include_str!("../../../../examples/subprocess.bl")
        .replace(
            "process parent {",
            "process parent { deadline queued \"10s\";",
        )
        .replace(
            "flow recover_error -> error_done;",
            "flow recover_error -> called;",
        )
        .replace("bind recover_error.result -> error_done.result;", "");
    transpile(&valid).unwrap();
}

const ALTERNATIVES: &str = include_str!("../../../../examples/alternatives.bl");

#[test]
fn alternative_inputs_cover_every_continuing_route() {
    transpile(ALTERNATIVES).unwrap();
    let with_stop = ALTERNATIVES.replace("process route", "error_event stopped {} process route");
    let missing = with_stop.replace("bind third.result -> done.value;", "");
    reject(&missing, "missing binding: done.value");
    transpile(&missing.replace("flow third -> done;", "flow third -> stopped;")).unwrap();

    let nested = with_stop.replace("process route", "xor_split inner {} process route").replace(
        "flow gate -> first when start.flag;",
        "flow gate -> inner when start.flag; flow inner -> first when start.flag; flow inner -> done else;",
    );
    reject(&nested, "missing binding: done.value");
    transpile(&nested.replace("flow inner -> done else;", "flow inner -> stopped else;")).unwrap();
    transpile(&nested.replace("flow inner -> done else;", "flow inner -> second else;")).unwrap();
    let ambiguous = ALTERNATIVES.replace(
        "bind first.result -> done.value;",
        "bind start.amount -> done.value;",
    );
    reject(&ambiguous, "ambiguous binding: done.value");
}

#[test]
fn alternative_inputs_must_cover_tasks_children_and_waits() {
    let routed = ALTERNATIVES
        .replace("-> done;", "-> consume;")
        .replace("-> done.value;", "-> consume.value;")
        .replace("  bind third.result -> consume.value;", "")
        .replace(
            "process route {",
            "error_event stopped {} CONSUMER\nprocess route { flow consume -> stopped;",
        );
    for consumer in [
        "decision_task consume { input value: Number?; output result: Number? = copy; literal_expression copy { output result: Number?; expression value; } }",
        "start_event entry { output value: Number?; } process child { flow entry -> done; bind entry.value -> done.value; } subprocess consume { process child; input value: Number?; output value: Number?; }",
        "pause_until consume { input value: DateTime; }",
    ] {
        let mut missing = routed.replace("CONSUMER", consumer);
        if consumer.starts_with("pause_until") {
            missing = missing
                .replace("Number?", "DateTime")
                .replace("amount + 1", "amount")
                .replace("amount + 2", "amount");
        }
        reject(&missing, "missing binding: consume.value");
        let covered = missing.replace(
            "flow consume -> stopped;",
            "flow consume -> stopped; bind third.result -> consume.value;",
        );
        transpile(&covered).unwrap();
    }
}

#[test]
fn child_success_and_recovery_can_supply_one_common_input() {
    let mut joined = include_str!("../../../../examples/subprocess.bl").to_owned();
    for outcome in ["error", "cancel", "terminate"] {
        joined = joined.replace(&format!("-> {outcome}_done"), "-> done");
    }
    transpile(&joined).unwrap();
    reject(
        &joined.replace("bind recover_cancel.result -> done.result;", ""),
        "missing binding: done.result",
    );
}

#[test]
fn parallel_joins_drop_branch_local_bindings() {
    let examples = include_str!("../../../../tools/dev-harness/examples/graph.bl");
    let parallel = examples
        .replace(
            "pair_done { input result: Pair;",
            "pair_done { input result: Number;",
        )
        .replace(
            "bind both.result -> pair_done.result;",
            "bind left.result -> pair_done.result; bind right.result -> pair_done.result;",
        );
    reject(&parallel, "missing binding: pair_done.result");

    let optional = examples
        .replace("offers_done { input result: List<Number>;", "offers_done { input result: Number;")
        .replace(
            "bind results.result -> offers_done.result;",
            "bind left.result -> offers_done.result; bind right.result -> offers_done.result; bind fallback.result -> offers_done.result;",
        );
    reject(&optional, "missing binding: offers_done.result");

    // A single possible conditional branch and a fallback cannot overlap.
    let (prefix, body) = optional.split_once("process offers {").unwrap();
    let single = body
        .replace("flow offer_fork -> right when start.total > 1000;", "")
        .replace("flow right -> results;", "")
        .replace("bind start.total -> right.total;", "")
        .replace("bind right.result -> results.value;", "")
        .replace("bind right.result -> offers_done.result;", "");
    transpile(&format!("{prefix}process offers {{ {single}")).unwrap();
}

#[test]
fn xor_reentry_uses_current_join_result_and_cannot_reuse_branch_values() {
    let cycle = XOR
        .replace("process route {", "xor_split again {} process route { deadline queued \"1s\";")
        .replace("flow chosen -> done;", "flow chosen -> again; flow again -> gate when chosen.result < 0; flow again -> done else;");
    transpile(&cycle).unwrap();
    reject(
        &cycle.replace("chosen.result < 0", "low.result < 0"),
        "unavailable",
    );
    reject(
        &cycle.replace(
            "again -> gate when chosen.result < 0",
            "again -> high when chosen.result > 0",
        ),
        "incompatible split",
    );
    let ambiguous = cycle.replace(
        "bind chosen.result -> done.result;",
        "bind low.result -> done.result; bind high.result -> done.result;",
    );
    reject(&ambiguous, "ambiguous binding");
}

#[test]
fn parallel_join_reentry_matches_only_the_current_split() {
    let cycle = include_str!("../../../../tools/dev-harness/examples/graph.bl")
        .replace("process parallel {", "xor_split again {} process parallel { deadline queued \"1s\";")
        .replace("flow both -> pair_done;", "flow both -> again; flow again -> parallel_fork when both.result.left < 0; flow again -> pair_done else;");
    transpile(&cycle).unwrap();
    let extra = cycle
        .replace(
            "Pair = {left: Number,",
            "Pair = {extra: Number, left: Number,",
        )
        .replace(
            "split parallel_fork; input left",
            "split parallel_fork; input extra: Number; input left",
        );
    let error = blkit::transpile_diagnostic(&extra, "join.bl").unwrap_err();
    assert!(
        error.message.contains("join input") && error.message.contains("both.extra"),
        "{error}"
    );
    let start = extra.find("input extra:").unwrap() + "input ".len();
    assert_eq!(error.span, Some(start..start + "extra".len()));
}

#[test]
fn project_availability_errors_point_to_the_input_or_expression_before_emission() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("blkit.toml"),
        "[project]\nname = \"routes\"\nblkit = \"0.1.0\"\nbuild_target = \"crate\"\n",
    )
    .unwrap();
    let cases = [
        (SIMPLE.replace(
            "process route {",
            "process route { repeat_pre echo while echo.result < 3 initial echo.result max_iterations 2;",
        ), "flow.bl", "initial echo.result", "initial ".len()),
        (SIMPLE.replace(
            "process route {",
            "process route { repeat_pre echo while echo.result < 3 initial echo.result + echo.result max_iterations 2;",
        ), "flow.bl", "initial echo.result", "initial ".len()),
        (XOR.replace("when start.amount", "when high.result"), "flow.bl", "when high.result", "when ".len()),
        (SIMPLE
            .replace("start { output amount: Number;", "start { output amount: List<Number>;")
            .replace("done { input result: Number;", "done { input result: List<Number>;")
            .replace("process route {", "process route { multi_instance echo each echo.result parallel;"),
            "flow.bl", "each echo.result", "each ".len()),
        (ALTERNATIVES.replace("bind third.result -> done.value;", ""), "nodes.bl", "input value: Number?", "input ".len()),
    ];
    for (source, path, needle, offset) in cases {
        let index = source.find("process route").unwrap();
        let nodes = &source[..index];
        let header = source.split("start_event").next().unwrap();
        let flow = format!("{header}# café\n{}", &source[index..]);
        std::fs::write(root.path().join("nodes.bl"), nodes).unwrap();
        std::fs::write(root.path().join("flow.bl"), &flow).unwrap();
        let error = blkit::project::Project::load(root.path())
            .unwrap()
            .transpile()
            .unwrap_err();
        let body = if path == "flow.bl" {
            flow.as_str()
        } else {
            nodes
        };
        let byte = body.find(needle).unwrap() + offset;
        assert!(
            error.contains(&format!("{path}: ")) && error.contains(&format!("at byte {byte}")),
            "{error}"
        );
        assert!(!root.path().join(".blkit/src/lib.rs").exists());
    }
}

#[test]
fn orphaned_route_annotations_cannot_panic_validation() {
    let mut program = parse(&XOR.replace("when start.amount", "when high.result")).unwrap();
    let graph = program.processes[0].source_graph.as_mut().unwrap();
    graph.flows = vec![("start".into(), "done".into())];
    assert!(
        validate(&program)
            .unwrap_err()
            .contains("route without matching flow")
    );
}

#[test]
fn availability_locations_allow_nodes_named_like_statements() {
    for name in [
        "flow",
        "repeat_pre",
        "repeat_post",
        "multi_instance",
        "initial",
    ] {
        let source = SIMPLE.replace("process route {", "process route { repeat_pre echo while echo.result < 3 initial echo.result max_iterations 2;").replace("echo", name);
        let error = blkit::transpile_diagnostic(&source, "loop.bl").unwrap_err();
        let start = source.find(&format!(" initial {name}.result")).unwrap() + " initial ".len();
        assert!(error.message.contains("unavailable"), "{error}");
        assert_eq!(
            error.span,
            Some(start..start + name.len() + ".result".len()),
            "{name}"
        );
    }
}

#[test]
fn unreachable_child_candidate_is_invalid_even_with_a_valid_recovery_binding() {
    let source = include_str!("../../../../examples/subprocess.bl").replace(
        "bind called.result -> done.result;",
        "bind called.result -> done.result; bind called.result -> error_done.result;",
    );
    reject(&source, "unavailable");
}

#[test]
fn and_join_discards_the_candidate_used_only_on_the_exceptional_path() {
    let base = include_str!("../../../../tools/dev-harness/examples/graph.bl");
    let (definitions, _) = base.split_once("process decide").unwrap();
    let source = format!(
        r#"{definitions}
end_event child_done {{ input result: Number; }}
error_event failed {{}}
subprocess called {{ process child; input total: Number; output result: Number; }}
process child {{ flow start -> child_done; bind start.total -> child_done.result; }}
process parent {{
 flow start -> parallel_fork;
 flow parallel_fork -> left as left;
 flow parallel_fork -> right as right;
 flow left -> called;
 flow called -> both;
 flow called -> review_order on error;
 flow right -> both;
 flow both -> fallback;
 flow fallback -> review_order;
 flow review_order -> failed;
 bind start.total -> left.total;
 bind start.total -> right.total;
 bind left.result -> called.total;
 bind called.result -> both.left;
 bind right.result -> both.right;
 bind start.total -> fallback.total;
 bind left.result -> review_order.total;
 bind fallback.result -> review_order.total;
}}"#
    );
    transpile(&source).unwrap();
    reject(
        &source.replace(
            "bind left.result -> review_order.total;",
            "bind start.total -> review_order.total;",
        ),
        "ambiguous",
    );
}

#[test]
fn http_routes_clear_incompatible_outputs_and_reject_invalid_handlers() {
    let source = r#"namespace delivery; version "1";
        http_service carrier {}
        start_event start { output fallback: String; }
        http_request call { method POST; service carrier; path "/"; body {} output price: String; }
        end_event done { input value: String; }
        end_event failed { input value: String; }
        error_event check {}
        process quote {
            flow start -> call;
            flow call -> done;
            bind call.price -> done.value;
            flow call -> failed on http_failure;
            bind call.reason -> failed.value;
            flow call -> check on uncertain;
        }"#;
    validate(&parse(source).unwrap()).unwrap();
    let status = source
        .replace("input value: String", "input value: Number?")
        .replace("price: String", "price: Number?")
        .replace("call.reason", "call.status");
    validate(&parse(&status).unwrap()).unwrap();
    for (before, after) in [
        ("call.price", "call.reason"),
        ("call.reason", "call.price"),
        ("on uncertain", "on http_failure"),
        ("on uncertain", "on error"),
        ("on uncertain", ""),
        ("flow start -> call;", "flow start -> call on uncertain;"),
        (
            "method POST; service carrier; path \"/\"; body {}",
            "method GET; service carrier; path \"/\";",
        ),
        (
            "flow start -> call;",
            "flow start -> call; bind start.fallback -> done.value;",
        ),
        (
            "flow call -> check on uncertain;",
            "flow call -> check on uncertain; repeat_post call while true max_iterations 2;",
        ),
        (
            "flow call -> check on uncertain;",
            "flow call -> check on uncertain; multi_instance call each [1] sequential;",
        ),
    ] {
        assert!(source.contains(before));
        let invalid = source.replace(before, after);
        assert!(
            parse(&invalid).and_then(|p| validate(&p)).is_err(),
            "{invalid}"
        );
    }
    let merged = source
        .replace(
            "error_event check {}",
            "pause_for check { duration \"1s\"; }",
        )
        .replace(
            "flow call -> check on uncertain;",
            "flow call -> check on uncertain; flow check -> done;",
        );
    reject(&merged, "unavailable");
    let cycle = merged
        .replace("process quote {", "process quote { deadline queued \"5s\";")
        .replace("flow check -> done;", "flow check -> call;")
        .replace("call.reason", "call.price");
    reject(&cycle, "unavailable");
    let child =
        include_str!("../../../../examples/subprocess.bl").replace("on error", "on http_failure");
    assert!(validate(&parse(&child).unwrap()).is_err());
}

const AI_FLOW: &str = r#"namespace documents;
version "1";

Analysis = {review: Bool, explanation: String};
ai_service analysis_service {}
start_event received { output criteria: String; }

ai_task analyse_document {
  service analysis_service;
  input criteria: String;
  input document: Attachment;
  prompt "Check the document against the supplied criteria and explain whether it meets them.";
  timeout "45s";
  output analysis: Analysis;
  output report: Attachment from analysis.explanation as markdown;
}

end_event analysed { input result: Analysis; }
error_event manual_review {}

process check_document {
  flow received -> analyse_document;
  bind received.criteria -> analyse_document.criteria;
  bind received.attachments[0] -> analyse_document.document;
  flow analyse_document -> analysed;
  bind analyse_document.analysis -> analysed.result;
  flow analyse_document -> manual_review on ai_failure;
  flow analyse_document -> manual_review on ai_refusal;
  flow analyse_document -> manual_review on ai_uncertain;
}
"#;

#[test]
fn ai_explicit_attachments_and_distinct_routes_to_one_target() {
    validate(&parse(AI_FLOW).unwrap()).unwrap();
    let reply = AI_FLOW.replace("error_event manual_review",r#"input_request details { prompt "Explain."; output attachments: String; } error_event manual_review"#)
        .replace("flow received -> analyse_document;", "flow received -> details; flow details -> analyse_document;")
        .replace("received.attachments[0]", "details.attachments[1]")
        .replace("received.criteria","details.attachments");
    validate(&parse(&reply).unwrap()).unwrap();
    let next = AI_FLOW.replace("error_event manual_review",r#"ai_task second { service analysis_service; input file: Attachment; prompt "Read."; output answer: Analysis; } error_event manual_review"#)
        .replace("flow analyse_document -> analysed;", "flow analyse_document -> second; bind analyse_document.report -> second.file; flow second -> analysed;")
        .replace("analyse_document.analysis ->","second.answer ->");
    validate(&parse(&next).unwrap()).unwrap();
    for file in [
        "received.attachments[-1]",
        "received.attachments[1.0]",
        "received.attachments[1e2]",
        "received.attachments[x]",
        "received.attachments[4294967296]",
        "received.criteria",
        "received.file[0]",
        "analyse_document.report",
    ] {
        assert!(
            parse(&AI_FLOW.replace("received.attachments[0]", file))
                .and_then(|p| validate(&p))
                .is_err(),
            "{file}"
        );
    }
}

#[test]
fn ai_rejects_invalid_rendering_scopes_and_mixed_outcomes() {
    for (a, b) in [
        (
            "analysis.explanation as markdown",
            "analysis.review as text",
        ),
        (
            "analysis.explanation as markdown",
            "analysis.explanation as json",
        ),
        (
            "analysis.explanation as markdown",
            "other.explanation as markdown",
        ),
        ("analysis.explanation as markdown", "analysis as text"),
        ("review: Bool", "review: List<Analysis>"),
        ("on ai_failure", "on http_failure"),
        ("on ai_failure", "on ai_refusal"),
        ("on ai_failure", "on error"),
        ("analyse_document.analysis ->", "analyse_document.status ->"),
        (
            "flow received -> analyse_document;",
            "flow received -> analyse_document on ai_uncertain;",
        ),
        (
            "flow analyse_document -> analysed;",
            "flow analyse_document -> analysed on ai_failure;",
        ),
        (
            "flow analyse_document -> manual_review on ai_failure;",
            "flow analyse_document -> manual_review;",
        ),
        ("received.attachments[0]", "outsider.attachments[0]"),
    ] {
        let invalid = AI_FLOW.replace(a, b);
        assert_ne!(AI_FLOW, invalid);
        assert!(parse(&invalid).and_then(|p| validate(&p)).is_err(), "{b}");
    }
}

#[test]
fn ai_diagnostics_and_results_are_exclusive_across_repeated_visits() {
    let source = AI_FLOW
        .replace("input result: Analysis;", "input result: String;")
        .replace("analyse_document.analysis ->", "analyse_document.reason ->");
    assert!(validate(&parse(&source).unwrap()).is_err());
    let refusal = source
        .replace("-> analysed;", "-> analysed on ai_refusal;")
        .replace("-> manual_review on ai_refusal;", "-> completed;")
        .replace(
            "error_event manual_review",
            "error_event completed {} error_event manual_review",
        );
    validate(&parse(&refusal).unwrap()).unwrap();
    let cycle = AI_FLOW.replace("process check_document {",r#"pause_for again { duration "1s"; } process check_document { deadline queued "5s";"#)
        .replace("flow analyse_document -> analysed;", "flow analyse_document -> again; flow again -> analyse_document; flow analyse_document -> analysed on ai_refusal;")
        .replace("flow analyse_document -> manual_review on ai_refusal;", "");
    assert!(
        validate(&parse(&cycle).unwrap())
            .unwrap_err()
            .contains("unavailable")
    );
}

#[test]
fn ai_cannot_select_a_parent_upload_from_a_child() {
    let child = format!("{AI_FLOW}
        start_event parent_start {{ output criteria: String; }}
        subprocess call {{ process check_document; input criteria: String; output result: Analysis; }}
        process parent {{
            flow parent_start -> call;
            bind parent_start.criteria -> call.criteria;
            flow call -> analysed;
            bind call.result -> analysed.result;
        }}");
    validate(&parse(&child).unwrap()).unwrap();
    let leak = child.replace("received.attachments[0]", "parent_start.attachments[0]");
    assert!(
        validate(&parse(&leak).unwrap())
            .unwrap_err()
            .contains("outside process")
    );
    let merged = AI_FLOW.replace(
        "-> manual_review on ai_failure",
        "-> analysed on ai_failure",
    );
    assert!(
        validate(&parse(&merged).unwrap())
            .unwrap_err()
            .contains("unavailable")
    );
}

#[test]
fn ai_missing_business_output_is_reported_for_manually_modified_programs() {
    let mut program = parse(AI_FLOW).unwrap();
    for peer in &mut program.peer_nodes {
        if let PeerKind::Ai(task) = &mut peer.kind {
            task.outputs.clear();
        }
    }
    assert!(validate(&program).is_err());
}

#[test]
fn ai_refusal_cannot_share_a_join_binding_with_success() {
    let valid=XOR.replace("decision_task high { input amount: Number; output result: Number = value; literal_expression value { output result: Number; expression amount; } }",
    r#"ai_service estimations {} ai_task high { service estimations; input amount: Number; prompt "Estimate."; output result: Number; }"#);
    validate(&parse(&valid).unwrap()).unwrap();
    reject(
        &valid.replace(
            "flow high -> chosen;",
            "flow high -> chosen; flow high -> chosen on ai_refusal;",
        ),
        "unavailable",
    );
}

#[test]
fn ai_shared_record_expansion_is_bounded_before_codegen() {
    let mut records = "Base = {value: String};\n".to_owned();
    let mut ty = "Base".to_owned();
    for name in "ABCDEFGHIJKLMNOP".chars() {
        records.push_str(&format!(
            "Layer{name} = {{left: List<{ty}>, right: List<{ty}>}};\n"
        ));
        ty = format!("Layer{name}");
    }
    let source = AI_FLOW
        .replace("Analysis = {review: Bool, explanation: String};", &records)
        .replace("Analysis", &ty)
        .replace("analysis.explanation as markdown", "analysis as json");
    let parsed = parse(&source).unwrap();
    let error = validate(&parsed).unwrap_err();
    assert!(error.contains("schema"), "{error}");
}

#[test]
fn boundary_selection_and_hosts() {
    let source = SIMPLE
        .replace(
            "process route",
            r#"
        boundary_timer overdue { attached_to echo; duration "1s"; interrupting false; }
        boundary_end noted {}
        process other { flow start -> echo; flow echo -> done;
            bind start.amount -> echo.amount; bind echo.result -> done.result; }
        process route"#,
        )
        .replace(
            "flow echo -> done;\n  bind",
            "flow echo -> done; flow echo.overdue -> noted;\n  bind",
        );
    validate(&parse(&source).unwrap()).unwrap();
    for (from, to) in [
        ("echo.overdue", "overdue"),
        ("echo.overdue", "start.overdue"),
        ("echo.overdue", "echo.result"),
        ("attached_to echo", "attached_to start"),
        ("attached_to echo", "attached_to done"),
        ("1s", "0s"),
        ("overdue", "result"),
        ("interrupting false;", ""),
        (
            "interrupting false;",
            "interrupting false; interrupting false;",
        ),
        (
            "echo.overdue -> noted;",
            "echo.overdue -> noted; flow echo.overdue -> done;",
        ),
        ("duration", "when true; duration"),
    ] {
        assert!(transpile(&source.replace(from, to)).is_err(), "{to}");
    }
}

#[test]
fn boundary_error_order_and_filter_environment() {
    let source = include_str!("../../../../examples/subprocess.bl")
        .replace(
            "process parent",
            r#"
            boundary_error named { attached_to called; when reason == "failed"; }
            boundary_error other { attached_to called; }
            process parent"#,
        )
        .replace(
            "flow called -> recover_error on error;",
            "flow called.named -> recover_error; flow called.other -> recover_error;",
        );
    validate(&parse(&source).unwrap()).unwrap();
    for (from, to) in [
        (
            "named -> recover_error; flow called.other",
            "other -> recover_error; flow called.named",
        ),
        ("when reason == \"failed\";", ""),
        ("reason", "status"),
        (
            "called.other -> recover_error",
            "called -> recover_error on error",
        ),
        ("when reason", "interrupting false; when reason"),
    ] {
        assert!(transpile(&source.replace(from, to)).is_err(), "{to}");
    }
}

#[test]
fn boundary_predicate_and_handler_availability() {
    let source = SIMPLE
        .replace(
            "process route",
            r#"
        boundary_condition skip { attached_to echo; when start.amount > 2; interrupting true; }
        end_event skipped { input result: Number; }
        process route"#,
        )
        .replace(
            "flow echo -> done;",
            "flow echo -> done; flow echo.skip -> skipped; bind start.amount -> skipped.result;",
        );
    validate(&parse(&source).unwrap()).unwrap();
    for (from, to) in [
        ("start.amount > 2", "echo.result > 2"),
        ("start.amount > 2", "start.amount"),
        ("start.amount -> skipped", "echo.result -> skipped"),
        ("interrupting true", "interrupting false"),
        ("echo.skip -> skipped", "echo.skip -> echo"),
        (
            "flow echo.skip -> skipped; bind start.amount -> skipped.result;",
            "flow echo.skip -> done;",
        ),
    ] {
        assert!(transpile(&source.replace(from, to)).is_err(), "{to}");
    }
}

#[test]
fn boundary_sibling_visibility_is_limited_to_the_predicate() {
    let src = include_str!("../../../../tools/dev-harness/examples/graph.bl")
        .replace("process parallel", r#"
            boundary_condition priced { attached_to left; when right.result > 0; interrupting true; }
            process parallel"#)
        .replace("flow left -> both;", "flow left -> both; flow left.priced -> fallback; flow fallback -> both; bind start.total -> fallback.total; bind fallback.result -> both.left;");
    validate(&parse(&src).unwrap()).unwrap();
    for (from, to) in [
        ("right.result > 0", "review_order.result == Decision.review"),
        ("right.result > 0", "both.result.left > 0"),
        ("right.result > 0", "now() == now()"),
        (
            "start.total -> fallback.total",
            "right.result -> fallback.total",
        ),
        (
            "fallback.result -> both.left",
            "fallback.result -> both.right",
        ),
        ("flow fallback -> both;", "flow fallback -> pair_done;"),
    ] {
        assert!(transpile(&src.replacen(from, to, 1)).is_err(), "{to}");
    }
}
