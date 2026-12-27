//! Exercise generated applications through the public CLI in one shared build.
#![cfg(unix)]

use super::{MANIFEST, project, test_cargo};
use std::{fs, net::TcpListener, os::unix::fs::PermissionsExt, process::Command};

const PURE: &str = r#"namespace orders;
version "1";
Order = {note: String?, prices: List<Number>};
start_event submitted { output order: Order; }
input_request adjust { prompt "Revised order?"; output revision: Order; }
end_event saved { input original: Order; input revised: Order; }
process edit {
  flow submitted -> adjust;
  flow adjust -> saved;
  bind submitted.order -> saved.original;
  bind adjust.revision -> saved.revised;
}

start_event submit { output labels: Dictionary; output bills: Dictionary<Number>; }
end_event reported { input labels: Dictionary; input bills: Dictionary<Number>; }
process report {
  flow submit -> reported;
  bind submit.labels -> reported.labels;
  bind submit.bills -> reported.bills;
}

start_event begin { output amount: Number; }
cancel_event withdrawn {}
terminate_event stopped {}
pause_for hold { duration "1m"; }
process cancel { flow begin -> withdrawn; }
process terminate { flow begin -> stopped; }
process stall { flow begin -> hold; flow hold -> stopped; }

and_split fork {}
xor_split route {}
process double_check {
  flow begin -> fork;
  flow fork -> adjust as first;
  flow fork -> route as second;
  flow route -> adjust when begin.amount > 0;
  flow route -> stopped else;
  flow adjust -> stopped;
}

input_request score { prompt "Score?"; output amount: Number; }
process rejected_transition {
  flow begin -> score;
  flow score -> route;
  flow route -> withdrawn when 1 / score.amount > 0;
  flow route -> stopped else;
}

decision_task reciprocal {
  input amount: Number;
  output result: Number = inverse;
  literal_expression inverse { output result: Number; expression 1 / amount; }
}
end_event calculated { input result: Number; }
process calculate {
  flow begin -> reciprocal;
  flow reciprocal -> calculated;
  bind begin.amount -> reciprocal.amount;
  bind reciprocal.result -> calculated.result;
}"#;

const ORDERS: &str = r#"namespace orders;
version "1";
test reversed {
  process edit;
  input { order: { prices: [1, 2], note: null } }
  reply adjust { revision: { prices: [3, 4], note: "private-reply" } }
  expect completed { original: { note: null, prices: [1, 2] }, revised: { note: "private-reply", prices: [4, 3] } };
}
test revised {
  process edit;
  input { order: { prices: [1, 2], note: null } }
  reply adjust { revision: { prices: [3.00, 4], note: "private-reply" } }
  expect completed { revised: { note: "private-reply", prices: [3, 4] }, original: { note: null, prices: [1.0, 2] } };
}
test dictionary {
  process report;
  input { labels:{ "private-key":[1.234567890123456789,"1.00",false] }, bills:{fee:1.234567890123456789} }
  expect completed { bills:{fee:1.2345678901234567890}, labels:{ "private-key":[1.2345678901234567890,"1.00",false] } };
}
test wrong_type {
  process report;
  input { labels:{ "private-key":1 }, bills:{} }
  expect completed { labels:{ "private-key":"1" }, bills:{} };
}
test cancelled_order { process cancel; input { amount: 0 } expect cancelled withdrawn; }
test terminated_order { process terminate; input { amount: 0 } expect terminated stopped; }
test divide_by_zero { process calculate; input { amount: 0 } expect failed; }
test duplicate_request {
  process double_check;
  input { amount: 1 }
  reply adjust { revision: { prices: [], note: null } }
  expect terminated stopped;
}
test never_consumed {
  process rejected_transition;
  input { amount: 0 }
  reply score { amount: 0 }
  expect failed;
}
test stalled { process stall; timeout "1s"; input { amount: 0 } expect failed; }
test after_stall { process calculate; input { amount: 4 } expect completed 0.25; }"#;

const APPROVAL: &str = r#"namespace demo;
version "1.0";
test unused {
  process approval;
  input {}
  reply review { approved: true }
  reply review { approved: false }
  expect completed true;
}
test approved { process approval; input {} reply review { approved: true } expect completed true; }"#;

const ONBOARDING: &str = r#"namespace guide;
version "1";
test it_first {
  process run;
  input { remote: true, role: "engineer" }
  reply it { ready: true }
  reply hr { ready: false }
  expect completed "blocked by HR";
}
test hr_first {
  process run;
  input { remote: true, role: "engineer" }
  reply hr { ready: true }
  reply it { ready: false }
  expect completed "blocked by IT";
}
test wrong_peer {
  process run;
  timeout "1s";
  input { remote: true, role: "private-input" }
  reply hr { ready: true }
  reply hr { ready: false }
  expect failed;
}"#;

const PARENT: &str = r#"namespace shipping;
version "1";
subprocess get_quote {
  process quote_parcel;
  input postcode: String;
  input weight: Number;
  output quote: ShippingQuote;
}
input_request veto { prompt "Stop?"; output stop: Bool; }
and_split opposites {}
error_event early_quote {}
terminate_event stop {}
process cancel_pending {
  flow parcel -> opposites;
  flow opposites -> veto as reviewer;
  flow opposites -> shipping_quote as network;
  bind parcel.postcode -> shipping_quote.postcode;
  bind parcel.weight -> shipping_quote.weight;
  flow veto -> stop;
  flow shipping_quote -> early_quote;
  flow shipping_quote -> carrier_unavailable on http_failure;
  flow shipping_quote -> check_with_carrier on uncertain;
}
process via_child {
  flow parcel -> get_quote;
  bind parcel.postcode -> get_quote.postcode;
  bind parcel.weight -> get_quote.weight;
  flow get_quote -> quoted;
  bind get_quote.quote -> quoted.quote;
}"#;

const RETRY: &str = r#"namespace shipping;
version "1";
mock shipping_quote {
  when { postcode: "0800", weight: 4.2 }
  respond { status: 503, body: {} }
  respond { status: 503, body: {} }
  respond { status: 200, body: { amount: "16.00", currency: "AUD" } }
}
mock shipping_quote { when { postcode: "busy" } delay "4s"; respond {status:422,body:{}} }
mock shipping_quote { when { postcode: "slow" } timeout; timeout; timeout; }
mock shipping_quote { when { postcode: "short" } respond { status: 503, body: {} } }"#;

const REJECT: &str = r#"namespace shipping;
version "1";
mock shipping_quote {
  when { postcode: "0800" }
  respond { status: 422, body: { error: "private-response" } }
}"#;

const SHIPPING: &str = r#"namespace shipping;
version "1";
test retry_then_quote {
  process quote_parcel; use_mock "mocks/retry.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect completed { currency: "AUD", amount: 16 };
  expect calls shipping_quote 3;
}
test reject {
  process quote_parcel; use_mock "mocks/reject.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect business_error carrier_unavailable;
  expect calls shipping_quote 1;
}
test wrong_count {
  process quote_parcel; use_mock "mocks/reject.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect business_error carrier_unavailable;
  expect calls shipping_quote 2;
}
test wrong_event {
  process quote_parcel; use_mock "mocks/reject.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect business_error check_with_carrier;
}
test provider_timeout {
  process quote_parcel; use_mock "mocks/retry.mock.bl";
  input { postcode: "slow", weight: 4.2 }
  expect business_error check_with_carrier;
  expect calls shipping_quote 3;
}
test skipped {
  process quote_parcel;
  input { postcode: "0800", weight: 0 }
  expect business_error too_light;
  expect calls shipping_quote 0;
}
test no_selection {
  process quote_parcel;
  input { postcode: "0800", weight: 4.2 }
  expect failed;
}
test overlap {
  process quote_parcel; use_mock "mocks/retry.mock.bl"; use_mock "mocks/reject.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect failed;
}
test short_sequence {
  process quote_parcel; use_mock "mocks/retry.mock.bl";
  input { postcode: "short", weight: 4.2 }
  expect failed;
}
test nested_calls {
  process via_child; use_mock "mocks/retry.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect completed { amount: 16, currency: "AUD" };
  expect calls shipping_quote 3;
}
test nested_error {
  process via_child; use_mock "mocks/reject.mock.bl";
  input { postcode:"0800",weight:4.2 }
  expect business_error carrier_unavailable;
  expect calls shipping_quote 1;
}
test reply_during_send {
  process cancel_pending; use_mock "mocks/retry.mock.bl";
  timeout "2s";
  input { postcode:"busy",weight:4.2 }
  reply veto {stop:true}
  expect terminated stop;
  expect calls shipping_quote 1;
}
test retry_again {
  process quote_parcel; use_mock "mocks/retry.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect completed { amount: 16, currency: "AUD" };
  expect calls shipping_quote 3;
}"#;

#[test]
fn isolated_generated_cases_continue_after_failures_without_live_traffic() {
    let onboarding = include_str!("../../../../docs/users/examples/onboarding.md")
        .split_once("```bl\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0
        .replace("Required equipment ready?", "Paperwork complete?");
    assert_eq!(onboarding.matches("Paperwork complete?").count(), 2);
    let reply_analysis=include_str!("../../../../examples/document_analysis.bl")
        .replace("namespace documents;","namespace replydocs;")
        .replace("error_event manual_review",r#"input_request details {prompt "Please attach both versions."; output note: String;} error_event manual_review"#)
        .replace("flow received -> analyse_document;","flow received -> details; flow details -> analyse_document;")
        .replace("received.attachments[0]","details.attachments[1]");
    let shipping = include_str!("../../../../examples/shipping_quote.bl")
        .replace("retry_delay \"1s\"", "retry_delay \"10ms\"")
        .replace("process quote_parcel", "xor_split gate {} error_event too_light {} process quote_parcel")
        .replace("flow parcel -> shipping_quote;", "flow parcel -> gate; flow gate -> too_light when parcel.weight == 0; flow gate -> shipping_quote else;");
    let manifest = MANIFEST.replace("\"crate\"", "\"api-worker-split\"");
    let sentinel = "PRIVATE_DEPLOYMENT_704312";
    let root = project(
        &manifest,
        &[
            (
                "approval.bl",
                include_str!("../../../../examples/input_request.bl"),
            ),
            ("orders.bl", PURE),
            (
                "analysis.bl",
                include_str!("../../../../examples/document_analysis.bl"),
            ),
            ("tests/text.txt", "private-document"),
            ("tests/first.txt", "ignored"),
            ("reply_docs.bl", &reply_analysis),
            (
                "tests/alternate.mock.bl",
                r#"namespace documents; version "1"; mock analyse_document { when {criteria:"ok"} respond {result:{review:true,explanation:"needs review"}} }"#,
            ),
            (
                "tests/attached.mock.bl",
                r#"namespace replydocs; version "1"; mock analyse_document { when {document:file("text.txt")} respond {result:{review:true,explanation:"second"}} }"#,
            ),
            (
                "tests/attached.test.bl",
                r#"namespace replydocs; version "1";
test second_reply_file {
    process check_document;
    use_mock "attached.mock.bl";
    input {criteria:"ok"}
    reply details {note:"updated"}
    attach details "first.txt" as "text/plain";
    attach details "text.txt" as "text/plain";
    expect completed {review:true,explanation:"second"};
    expect calls analyse_document 1;
}"#,
            ),
            (
                "tests/analysis.mock.bl",
                r#"namespace documents; version "1";
mock analyse_document { when {criteria:"ok",document:file("text.txt")} respond {result:{review:false,explanation:"ok"}} }
mock analyse_document { when {criteria:"invalid"} respond {raw:"not json"} }
mock analyse_document { when {criteria:"refuse"} refusal; }
mock analyse_document { when {criteria:"late"} uncertain; }
"#,
            ),
            (
                "tests/analysis.test.bl",
                r#"namespace documents;version "1";
test first_analysis {process check_document;use_mock "analysis.mock.bl";input {criteria:"ok"} attach received "text.txt" as "text/plain"; expect completed {review:false,explanation:"ok"}; expect calls analyse_document 1;}
test isolated_analysis {process check_document;use_mock "alternate.mock.bl";input {criteria:"ok"} attach received "text.txt" as "text/plain"; expect completed {review:true,explanation:"needs review"}; expect calls analyse_document 1;}
test refused {process check_document;use_mock "analysis.mock.bl";input {criteria:"refuse"} attach received "text.txt" as "text/plain";expect business_error manual_review;expect calls analyse_document 1;}
test invalid_analysis {process check_document;use_mock "analysis.mock.bl";input {criteria:"invalid"} attach received "text.txt" as "text/plain";expect business_error manual_review;expect calls analyse_document 1;}
test uncertain {process check_document;use_mock "analysis.mock.bl";input {criteria:"late"} attach received "text.txt" as "text/plain";expect business_error manual_review;expect calls analyse_document 1;}
test missing_upload {process check_document;input {criteria:"ok"} expect business_error manual_review;expect calls analyse_document 0;}
test unexpected_ai {process check_document;input {criteria:"ok"} attach received "text.txt" as "text/plain";expect business_error manual_review;}
"#,
            ),
            ("onboarding.bl", &onboarding),
            ("shipping.bl", &shipping),
            ("parent.bl", PARENT),
            ("tests/shipping.test.bl", SHIPPING),
            ("tests/mocks/retry.mock.bl", RETRY),
            ("tests/mocks/reject.mock.bl", REJECT),
            ("tests/mocks/unused.mock.bl", sentinel),
            ("tests/approval.test.bl", APPROVAL),
            ("tests/onboarding.test.bl", ONBOARDING),
            ("cases/orders.test.bl", ORDERS),
            (".blkit/Cargo.toml", sentinel),
            (".blkit/Cargo.lock", sentinel),
            (".blkit/src/lib.rs", sentinel),
            ("Cargo.lock", sentinel),
            ("blkit.db", sentinel),
            ("token", "private-token"),
        ],
    );
    let scratch = root.join("temporary");
    fs::create_dir(&scratch).unwrap();
    let trap = TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let origin = format!("https://{}", trap.local_addr().unwrap());
    let cargo = test_cargo::command();
    let wrapper = root.join("cargo-wrapper");
    let builds = root.join("builds");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
if [ "$1" = build ]; then echo build >> "$BUILDS"; fi
exec "$PYTHON" "$DRIVER" --nested "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
        .arg("test")
        .arg(&root)
        .env("CARGO", wrapper)
        .env("PYTHON", cargo.get_program())
        .env("DRIVER", cargo.get_args().next().unwrap())
        .env("BUILDS", &builds)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TARGET_DIR", test_cargo::target())
        .env("TMPDIR", &scratch)
        .env("BLKIT_AI_ANALYSIS_SERVICE_BASE_URL", &origin)
        .env("BLKIT_AI_ANALYSIS_SERVICE_API_KEY_FILE", root.join("token"))
        .env("BLKIT_HTTP_ALLOWED_ORIGINS", &origin)
        .env("BLKIT_HTTP_CARRIER_ORIGIN", &origin)
        .env("BLKIT_HTTP_CARRIER_BASE_URL", &origin)
        .env("BLKIT_HTTP_CARRIER_TOKEN_FILE", root.join("token"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stdout}\n{stderr}");
    assert_eq!(
        stdout,
        "FAIL reversed
PASS revised
PASS dictionary
FAIL wrong_type
PASS cancelled_order
PASS terminated_order
PASS divide_by_zero
FAIL duplicate_request
FAIL never_consumed
FAIL stalled
PASS after_stall
PASS first_analysis
PASS isolated_analysis
PASS refused
PASS invalid_analysis
PASS uncertain
PASS missing_upload
FAIL unexpected_ai
FAIL unused
PASS approved
PASS second_reply_file
PASS it_first
PASS hr_first
FAIL wrong_peer
PASS retry_then_quote
PASS reject
FAIL wrong_count
FAIL wrong_event
PASS provider_timeout
PASS skipped
FAIL no_selection
FAIL overlap
FAIL short_sequence
PASS nested_calls
PASS nested_error
PASS reply_during_send
PASS retry_again
24 passed, 13 failed, 37 selected\n",
        "{stderr}"
    );
    for (name, details) in [
        (
            "reversed",
            &["cases/orders.test.bl", "line 7", "prices"][..],
        ),
        ("wrong_type", &["labels"]),
        ("duplicate_request", &["adjust", "ambiguous"]),
        ("never_consumed", &["score", "unused", "failed"]),
        ("stalled", &["timeout", "waiting"]),
        ("unused", &["review", "completed"]),
        ("wrong_peer", &["hr", "waiting"]),
        (
            "wrong_count",
            &[
                "tests/shipping.test.bl",
                "line 19",
                "shipping_quote",
                "expected 2",
                "observed 1",
            ],
        ),
        ("wrong_event", &["terminal"]),
        ("no_selection", &["mock"]),
        ("unexpected_ai", &["mock"]),
        ("overlap", &["ambiguous"]),
        ("short_sequence", &["exhausted"]),
    ] {
        assert!(
            stderr
                .lines()
                .any(|line| line.contains(name) && details.iter().all(|word| line.contains(word))),
            "{name}: {stderr}"
        );
    }
    for secret in [
        origin.as_str(),
        sentinel,
        "private-token",
        "private-input",
        "private-reply",
        "private-key",
        "private-response",
        "\x1b",
        "\r",
    ] {
        assert!(!stderr.contains(secret), "{stderr}");
    }
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(fs::read_to_string(builds).unwrap(), "build\n");
    assert_eq!(fs::read_dir(scratch).unwrap().count(), 0);
    assert_eq!(
        fs::read_to_string(root.join("blkit.toml")).unwrap(),
        manifest
    );
    for path in [
        ".blkit/Cargo.toml",
        ".blkit/Cargo.lock",
        ".blkit/src/lib.rs",
        "Cargo.lock",
        "blkit.db",
    ] {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), sentinel);
    }
}

fn executable(path: &std::path::Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn help_completions_and_invalid_selections_never_build() {
    let root = project(MANIFEST, &[]);
    let cargo = root.join("cargo");
    executable(&cargo, "touch built; exit 9");
    let invoke = |args: &[&str], success: bool| {
        let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
            .current_dir(&root)
            .env("CARGO", &cargo)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.success(), success, "{args:?}: {output:?}");
        assert!(!root.join("built").exists() && !root.join(".blkit").exists());
        if success {
            String::from_utf8(output.stdout).unwrap()
        } else {
            assert!(output.stdout.is_empty());
            String::from_utf8(output.stderr).unwrap()
        }
    };
    let help = invoke(&["test", "--help"], true);
    assert!(help.contains("--case") && help.contains("PROJECT_DIR"));
    let completions = invoke(&["--completions", "bash"], true);
    assert!(completions.contains("test") && completions.contains("--case"));
    for args in [
        &["test", "--case"][..],
        &["test", "--live"],
        &["test", ".", "."],
        &["test", "--case", "x", "--case", "x"],
    ] {
        assert!(invoke(args, false).contains("invalid arguments"));
    }
    assert!(invoke(&["test"], false).contains("no .bl"));
    fs::write(
        root.join("approval.bl"),
        include_str!("../../../../examples/input_request.bl"),
    )
    .unwrap();
    assert!(invoke(&["test"], false).contains("no test cases"));
    fs::write(root.join("orders.bl"), PURE).unwrap();
    fs::write(
        root.join("invalid.test.bl"),
        r#"namespace orders; version "1";
test invalid {process report; input {labels:{a:[null]},bills:{}} expect failed;}"#,
    )
    .unwrap();
    assert!(invoke(&["test"], false).contains("input expects"));
    fs::remove_file(root.join("invalid.test.bl")).unwrap();
    fs::write(root.join("approval.test.bl"), APPROVAL).unwrap();
    assert!(invoke(&["test", "--case", "Approved"], false).contains("no test case matches"));
    fs::write(
        root.join("approval.test.bl"),
        APPROVAL.replace("approved: false", "approved: \"PRIVATE_CASE_92\""),
    )
    .unwrap();
    let stderr = invoke(&["test", "--case", "approved"], false);
    assert!(
        stderr.contains("approval.test.bl")
            && stderr.contains("line 7")
            && stderr.contains("unused")
            && !stderr.contains("PRIVATE_CASE_92"),
        "{stderr}"
    );
}

#[test]
fn build_error_and_stopped_or_crashed_runners_cannot_satisfy_expect_failed() {
    let tests = r#"namespace demo; version "1.0";
test stopped { process approval; timeout "1s"; input {} expect failed; }
test crashed { process approval; input {} expect failed; }
test healthy { process approval; input {} expect completed true; }"#;
    let root = project(
        MANIFEST,
        &[
            (
                "app.bl",
                include_str!("../../../../examples/input_request.bl"),
            ),
            ("app.test.bl", tests),
        ],
    );
    let cargo = root.join("cargo");
    let scratch = root.join("scratch");
    fs::create_dir(&scratch).unwrap();
    let invoke = || {
        let output = Command::new(env!("CARGO_BIN_EXE_blkit"))
            .current_dir(&root)
            .env("CARGO", &cargo)
            .env("TMPDIR", &scratch)
            .arg("test")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            !stderr.contains("SENSITIVE") && !stderr.contains('\x1b'),
            "{stderr}"
        );
        assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
        (String::from_utf8(output.stdout).unwrap(), stderr)
    };
    executable(
        &cargo,
        r#"
if [ "$1" = clean ]; then touch cleaned; exit 0; fi
touch "$(dirname "$4")/Cargo.lock"
echo SENSITIVE >&2
echo SENSITIVE
exit 9"#,
    );
    let (stdout, stderr) = invoke();
    assert!(
        stdout.is_empty() && stderr.contains("build failed"),
        "{stdout}\n{stderr}"
    );
    assert!(root.join("cleaned").exists());
    executable(
        &root.join("runner"),
        r#"
echo SENSITIVE >&2
echo SENSITIVE
if [ ! -f ../../../stopped ]; then
  echo $$ > ../../../stopped
  kill -STOP $$
elif [ ! -f ../../../crashed ]; then
  touch ../../../crashed
  exit 9
fi
echo '{"progress":{"step":0,"status":"completed"},"observation":{"Finished":{"result":true,"terminal":null,"calls":{}}}}' > report.json"#,
    );
    executable(
        &cargo,
        r#"
package=$(basename "$(dirname "$(dirname "$4")")" | tr '[:upper:]' '[:lower:]')
printf '{"reason":"compiler-artifact","target":{"name":"%s-test"},"executable":"%s/runner"}\n' "$package" "$PWD"
"#,
    );
    let (stdout, stderr) = invoke();
    assert_eq!(
        stdout, "FAIL stopped\nFAIL crashed\nPASS healthy\n1 passed, 2 failed, 3 selected\n",
        "{stderr}"
    );
    assert!(stderr.contains("case timeout") && stderr.contains("runner failed"));
    let pid = fs::read_to_string(root.join("stopped")).unwrap();
    assert!(
        !Command::new("kill")
            .args(["-0", pid.trim()])
            .output()
            .unwrap()
            .status
            .success()
    );
}
