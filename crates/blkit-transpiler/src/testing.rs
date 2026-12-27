//! Project-local process examples, excluded from deployment generation.
mod literal;
pub(crate) fn wire_literal(program: &Program, ty: &Type, value: &Value) -> Option<Value> {
    Literal::typed(program, false, ty, value).map(Literal::wire)
}
fn uploads(
    p: &mut Parser<'_>,
    root: &Path,
    path: &Path,
    peer: &str,
) -> ResultOf<Vec<protocol::Upload>> {
    let mut files = Vec::new();
    let mut bytes = 0;
    while p.eat("attach") {
        let span = p.span();
        p.expect(peer)?;
        let relative = p.string()?;
        let content = crate::fixtures::file_contents(Some(root), path, &relative, span.clone())?;
        bytes += content.len();
        if files.len() >= blkit_core::inference::MAX_FILES
            || bytes > blkit_core::inference::MAX_FILE_BYTES
        {
            return Err(CompilerError::located("fixture file limits exceeded", span));
        }
        p.expect("as")?;
        let media = p.string()?;
        if !blkit_core::inference::valid_media(&media, &content) {
            return Err(CompilerError::located(
                "invalid file content or media type",
                span,
            ));
        }
        p.expect(";")?;
        files.push(protocol::Upload { media, content });
    }
    Ok(files)
}
mod protocol;
use crate::{
    CompilerError, Program, Type,
    fixtures::{Parser, ResultOf},
    graph::{PeerKind, SourceGraph, duration},
    lexer::Token,
    project::discover,
};
use literal::Literal;
use protocol::{Observation, Reply, Script};
pub use protocol::{Progress, Report};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

/// A validated script and its assertions. Only the script goes to the application.
pub struct TestCase {
    pub name: String,
    pub timeout: Duration,
    pub script: Script,
    file: String,
    replies: Vec<(usize, String)>,
    outcome_line: usize,
    outcome: Outcome,
    calls: Vec<(usize, String, u64)>,
}

enum Outcome {
    Completed(Literal),
    Named(&'static str, String),
    Failed,
}

impl TestCase {
    fn problem(&self, line: usize, message: &str) -> String {
        format!("{} line {line}, test {}: {message}", self.file, self.name)
    }

    /// Locate a failed step without exposing any input, reply or result.
    pub fn failure(&self, progress: Option<&Progress>, reason: &str) -> String {
        let (step, status) = progress.map_or((0, "launch"), |p| (p.step, p.status.as_str()));
        if let Some((line, peer)) = self.replies.get(step) {
            self.problem(
                *line,
                &format!("reply {} to {peer}: {reason} (state {status})", step + 1),
            )
        } else {
            self.problem(self.outcome_line, &format!("{reason} (state {status})"))
        }
    }

    /// Check only a finished runner's report. A failed runner is always a test error.
    pub fn assess(&self, report: Report) -> Result<(), String> {
        let progress = &report.progress;
        let fail = |reason: &str| self.failure(Some(progress), reason);
        let (result, terminal, calls) = match report.observation {
            Observation::MockFailure(error) => return Err(fail(&error)),
            Observation::Ambiguous => return Err(fail("ambiguous request")),
            Observation::Rejected => return Err(fail("reply rejected")),
            Observation::Finished {
                result,
                terminal,
                calls,
            } => (result, terminal, calls),
        };
        if progress.step != self.replies.len() {
            return Err(fail("unused reply"));
        }
        let status = match &self.outcome {
            Outcome::Completed(_) => "completed",
            Outcome::Failed => "failed",
            Outcome::Named(status, _) => status,
        };
        if progress.status != status {
            return Err(fail(&format!("expected {status}")));
        }
        match &self.outcome {
            Outcome::Completed(value) => {
                if let Some(field) = value.difference(&result, "result") {
                    return Err(fail(&format!("completed value differs at {field}")));
                }
            }
            Outcome::Named(_, name) if terminal.as_ref() != Some(name) => {
                return Err(fail(&format!("expected terminal {name}")));
            }
            _ => {}
        }
        for (line, name, want) in &self.calls {
            let observed = calls.get(name).copied().unwrap_or(0);
            if *want != observed {
                return Err(self.problem(
                    *line,
                    &format!("calls to {name}: expected {want}, observed {observed}"),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl crate::project::Project {
    fn test_cases(&self) -> ResultOf<Vec<TestCase>> {
        compile(&self.root, &self.programs_diagnostic()?)
    }
}

pub(crate) fn compile(root: &Path, programs: &[Program]) -> ResultOf<Vec<TestCase>> {
    let mut files = Vec::new();
    discover(root, &mut files, |name| name.ends_with(".test.bl")).map_err(|e| e.to_string())?;
    files.sort();
    let mut mocks = Vec::new();
    discover(root, &mut mocks, |name| name.ends_with(".mock.bl")).map_err(|e| e.to_string())?;
    let mut cases = Vec::new();
    let mut names = BTreeSet::new();
    for path in files {
        let file = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
        let text =
            fs::read_to_string(&path).map_err(|_| format!("{file}: cannot read test file"))?;
        let mut cursor = Parser::new(&text);
        let mut parse = || -> ResultOf<()> {
            let program = cursor.scope(programs)?;
            loop {
                cursor.expect("test")?;
                let span = cursor.span();
                let name = cursor.take(Token::Identifier)?;
                if !names.insert(name.to_owned()) {
                    return Err(CompilerError::located(
                        format!("duplicate test {name}"),
                        span,
                    ));
                }
                let test = parse_case(&mut cursor, program, &path, &mocks, programs, root, name)
                    .map_err(|e| e.context(&format!("test {name}")))?;
                cases.push(test);
                if cursor.finished() {
                    return Ok(());
                }
            }
        };
        parse().map_err(|mut e| {
            e.source_name = file.into_owned();
            if let Some(span) = &e.span {
                e.message = format!("line {}: {}", cursor.line(span.start), e.message);
            }
            e
        })?;
    }
    if cases.is_empty() {
        return Err("no test cases found in project".into());
    }
    Ok(cases)
}

fn fixtures(
    root: &Path,
    p: &mut Parser<'_>,
    path: &Path,
    mocks: &[PathBuf],
    programs: &[Program],
) -> ResultOf<String> {
    let mut selections = Vec::new();
    let mut files = Vec::new();
    while p.eat("use_mock") {
        let span = p.span();
        let relative = PathBuf::from(p.string()?);
        p.expect(";")?;
        if !relative.is_relative() {
            return Err(CompilerError::located(
                "expected a relative mock path",
                span,
            ));
        }
        let file = path.with_file_name(&relative);
        let resolved = file
            .canonicalize()
            .ok()
            .filter(|f| mocks.contains(f))
            .ok_or_else(|| {
                CompilerError::located(
                    "expected a discoverable project .mock.bl file",
                    span.clone(),
                )
            })?;
        if files.contains(&resolved) {
            return Err(CompilerError::located("duplicate mock selection", span));
        }
        selections.push(span);
        files.push(resolved);
    }
    crate::mocks::compile_in(programs, &files, Some(root)).map_err(|e| {
        let filename = Path::new(&e.source_name)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let span = files
            .iter()
            .position(|f| f == Path::new(&e.source_name))
            .map(|i| selections[i].clone())
            .unwrap_or_else(|| p.span());
        CompilerError::located(format!("invalid mock {filename}: {}", e.message), span)
    })
}

fn peer<'a>(program: &'a Program, graph: &SourceGraph, name: &str) -> Option<&'a PeerKind> {
    if !graph
        .flows
        .iter()
        .any(|(from, to)| from == name || to == name)
    {
        return None;
    }
    program
        .peer_nodes
        .iter()
        .find(|n| n.name == name)
        .map(|n| &n.kind)
}

fn object(
    p: &mut Parser<'_>,
    program: &Program,
    ports: &[(String, Type)],
    label: &str,
    start: bool,
) -> ResultOf<Value> {
    let span = p.span();
    let Some(value) = Literal::fields(program, start, ports, &p.literal(0)?) else {
        let schema = ports
            .iter()
            .map(|(k, t)| format!("{k}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CompilerError::located(
            format!("{label} expects {{{schema}}}"),
            span,
        ));
    };
    Ok(value.wire())
}

fn parse_case(
    p: &mut Parser<'_>,
    program: &Program,
    path: &Path,
    mocks: &[PathBuf],
    programs: &[Program],
    root: &Path,
    name: &str,
) -> ResultOf<TestCase> {
    p.expect("{")?;
    p.expect("process")?;
    let target = p.span();
    let process = p.take(Token::Identifier)?;
    let graph = program
        .processes
        .iter()
        .find(|x| x.name == process)
        .and_then(|x| x.source_graph.as_ref())
        .ok_or_else(|| CompilerError::located("unknown process", target.clone()))?;
    let (start_name, start) = graph
        .flows
        .iter()
        .find_map(|(name, _)| match peer(program, graph, name)? {
            PeerKind::Start { outputs } => Some((name, outputs)),
            _ => None,
        })
        .ok_or_else(|| CompilerError::located("missing start event", target))?;
    p.expect(";")?;
    let fixtures = fixtures(root, p, path, mocks, programs)?;
    let timeout = if p.eat("timeout") {
        let span = p.span();
        let value = duration(p.take(Token::String)?)
            .ok()
            .filter(|t| !t.is_zero() && std::time::Instant::now().checked_add(*t).is_some())
            .ok_or_else(|| CompilerError::located("expected a positive case timeout", span))?;
        p.expect(";")?;
        value
    } else {
        Duration::from_secs(30)
    };
    p.expect("input")?;
    let input = object(p, program, start, "input", true)?;
    let files = uploads(p, root, path, start_name)?;
    let mut replies = Vec::new();
    let mut steps = Vec::new();
    while p.eat("reply") {
        let span = p.span();
        let name = p.take(Token::Identifier)?;
        let Some(PeerKind::InputRequest { outputs, .. }) = peer(program, graph, name) else {
            return Err(CompilerError::located(
                "expected a root input_request peer",
                span,
            ));
        };
        let value = object(p, program, outputs, name, false)?;
        replies.push((p.line(span.start), name.to_owned()));
        steps.push(Reply {
            peer: name.to_owned(),
            value,
            files: uploads(p, root, path, name)?,
        });
    }
    let outcome_line = p.line(p.span().start);
    p.expect("expect")?;
    let outcome = outcome(p, program, graph)?;
    p.expect(";")?;
    let mut calls = Vec::new();
    while !p.eat("}") {
        let line = p.line(p.span().start);
        p.expect("expect")?;
        p.expect("calls")?;
        let span = p.span();
        let name = p.take(Token::Identifier)?;
        if !program
            .peer_nodes
            .iter()
            .any(|n| n.name == name && matches!(n.kind, PeerKind::Http(_) | PeerKind::Ai(_)))
        {
            return Err(CompilerError::located(
                "expected an http_request or ai_task in this scope",
                span,
            ));
        }
        if calls.iter().any(|(_, n, _)| n == name) {
            return Err(CompilerError::located("duplicate call assertion", span));
        }
        let span = p.span();
        let count = p
            .take(Token::Number)?
            .parse::<u64>()
            .map_err(|_| CompilerError::located("expected a nonnegative integer", span))?;
        calls.push((line, name.to_owned(), count));
        p.expect(";")?;
    }
    let script = Script {
        namespace: program.namespace.clone(),
        version: program.version.clone(),
        process: process.to_owned(),
        fixtures,
        input,
        files,
        replies: steps,
    };
    Ok(TestCase {
        name: name.to_owned(),
        file: path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned(),
        timeout,
        script,
        replies,
        outcome_line,
        outcome,
        calls,
    })
}

// Unhandled child terminals propagate with their original name. An
// outcome route on the subprocess consumes every child event of that kind.
fn has_terminal<'a>(program: &'a Program, root: &'a SourceGraph, name: &str, kind: &str) -> bool {
    let route = match kind {
        "Error" => "error",
        "Cancel" => "cancel",
        "Terminate" => "terminate",
        _ => return false,
    };
    let mut stack = vec![root];
    let mut visited = BTreeSet::new();
    while let Some(graph) = stack.pop() {
        for (_, target) in &graph.flows {
            match peer(program, graph, target) {
                Some(PeerKind::Terminal { kind: actual }) if target == name && *actual == kind => {
                    return true;
                }
                Some(PeerKind::Subprocess { process, .. })
                    if !graph
                        .routes
                        .iter()
                        .any(|r| r.source == *target && r.outcome.as_deref() == Some(route))
                        && visited.insert(process) =>
                {
                    if let Some(child) = program
                        .processes
                        .iter()
                        .find(|p| p.name == *process)
                        .and_then(|p| p.source_graph.as_ref())
                    {
                        stack.push(child);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn outcome(p: &mut Parser<'_>, program: &Program, graph: &SourceGraph) -> ResultOf<Outcome> {
    let span = p.span();
    let (kind, status) = match p.take(Token::Identifier)? {
        "completed" => {
            let raw = p.literal(0)?;
            let Some(value) =
                graph
                    .flows
                    .iter()
                    .find_map(|(_, name)| match peer(program, graph, name)? {
                        PeerKind::End { inputs } => match inputs.as_slice() {
                            [(_, ty)] => Literal::typed(program, false, ty, &raw),
                            _ => Literal::fields(program, false, inputs, &raw),
                        },
                        _ => None,
                    })
            else {
                return Err(CompilerError::located(
                    "expected result does not match a complete end shape",
                    span,
                ));
            };
            return Ok(Outcome::Completed(value));
        }
        "failed" => return Ok(Outcome::Failed),
        "business_error" => ("Error", "business-error"),
        "cancelled" => ("Cancel", "cancelled"),
        "terminated" => ("Terminate", "terminated"),
        _ => return Err(CompilerError::located("expected a terminal outcome", span)),
    };
    let span = p.span();
    let name = p.take(Token::Identifier)?;
    if !has_terminal(program, graph, name, kind) {
        return Err(CompilerError::located(
            format!("expected a {status} terminal in this process"),
            span,
        ));
    }
    Ok(Outcome::Named(status, name.to_owned()))
}

#[cfg(test)]
mod tests {
    use crate::project::Project;
    use std::{fs, path::Path};

    const APPROVAL: &str = include_str!("../../../examples/input_request.bl");
    const YES: &str = r#"namespace demo; version "1.0";
test approves { process approval; input {} reply review {approved:true} expect completed true; }"#;
    fn write(path: &Path, name: &str, text: &str) {
        let file = path.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    fn project() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        write(
            root.path(),
            "blkit.toml",
            "[project]\nname='suite'\nblkit='0.1.0'\nbuild_target='api-worker-split'\n",
        );
        write(root.path(), "orders.bl", APPROVAL);
        root
    }
    #[test]
    fn unused_inference_fixtures_are_valid_in_a_non_ai_runner() {
        let dir = project();
        let path = dir.path();
        let source = include_str!("../../../examples/document_analysis.bl")
            .split_once("process check_document")
            .unwrap()
            .0;
        write(path, "analysis.bl", source);
        write(
            path,
            "a.mock.bl",
            r#"namespace documents; version "1"; mock analyse_document { when {criteria:"ok"} refusal; }"#,
        );
        let temp = tempfile::Builder::new()
            .prefix("offline")
            .tempdir()
            .unwrap();
        Project::load(path)
            .unwrap()
            .write_mock_runner(temp.path())
            .unwrap();
        let manifest = fs::read_to_string(temp.path().join(".blkit/Cargo.toml")).unwrap();
        let fixtures = fs::read_to_string(temp.path().join("fixtures.json")).unwrap();
        assert!(manifest.contains("mock-inference") || fixtures == "[]");
    }
    #[test]
    fn ai_fixture_files_and_typed_results_are_checked_before_running() {
        let dir = project();
        let path = dir.path();
        write(
            path,
            "analysis.bl",
            include_str!("../../../examples/document_analysis.bl"),
        );
        let file = r#"namespace documents; version "1";
test checks {process check_document; use_mock "one.mock.bl";
 input {criteria:"check"} attach received "doc.txt" as "text/plain";
 expect completed {review:false,explanation:"ok"}; expect calls analyse_document 1;}"#;
        let mock = r#"namespace documents; version "1";
mock analyse_document {when {criteria:"check",document:file("doc.txt")}
respond {result:{review:false,explanation:"ok"}} refusal; timeout; failure; uncertain; respond {raw:"invalid"}}"#;
        write(path, "t/doc.txt", "private");
        write(path, "t/check.test.bl", file);
        write(path, "t/one.mock.bl", mock);
        let app = Project::load(path).unwrap();
        assert_eq!(app.test_cases().unwrap().len(), 1);
        let other = tempfile::tempdir().unwrap();
        write(other.path(), "private", "secret");
        #[cfg(unix)]
        std::os::unix::fs::symlink(other.path().join("private"), path.join("t/out")).unwrap();
        for source in [
            mock.replace("review:false", "review:42"),
            mock.replace("criteria:\"check\"", "criteria:true"),
            mock.replace("doc.txt", "out"),
            mock.replace("doc.txt", "../../outside"),
            format!("{mock} mock analyse_document {{when {{criteria:\"check\"}} timeout;}}"),
        ] {
            write(path, "t/one.mock.bl", &source);
            let Err(e) = app.test_cases() else {
                panic!("accepted bad mock")
            };
            assert!(!e.to_string().contains("secret"));
        }
        write(path, "t/one.mock.bl", mock);
        for source in [
            file.replace("doc.txt", "out"),
            file.replace("attach received", "attach other"),
            file.replace("doc.txt", "/tmp/other"),
        ] {
            write(path, "t/check.test.bl", &source);
            assert!(app.test_cases().is_err());
        }
    }
    #[test]
    fn approval_and_shipping_guides_resolve_together() {
        fn blocks(page: &str) -> Vec<&str> {
            page.split("```bl\n")
                .skip(1)
                .map(|s| s.split_once("\n```").unwrap().0)
                .collect()
        }
        let tests = blocks(include_str!("../../../docs/users/testing.md"));
        let http = blocks(include_str!("../../../docs/users/http.md"));
        let dir = project();
        let path = dir.path();
        write(path, "orders.bl", tests[0]);
        write(path, "shipping.bl", http[0]);
        write(path, "tests/mocks/carrier.mock.bl", http[1]);
        write(path, "tests/approval.test.bl", tests[1]);
        write(path, "tests/shipping.test.bl", tests[2]);
        let cases = Project::load(path).unwrap().test_cases().unwrap();
        assert_eq!(cases.len(), 3);
        assert_eq!(cases[0].script.replies[0].peer, "review");
        assert_eq!(cases[1].calls[0].2, 3);
        assert_eq!(cases[2].calls[0].2, 1);
    }

    #[test]
    fn unhandled_child_terminals_propagate_but_handlers_consume_them() {
        let root = project();
        let source = include_str!("../../../examples/subprocess.bl");
        write(root.path(), "child.bl", source);
        write(
            root.path(),
            "child.test.bl",
            r#"namespace orders; version "1.0";
test propagated { process parent; input {input:0} expect business_error failed; }"#,
        );
        let app = Project::load(root.path()).unwrap();
        assert!(app.test_cases().is_err());
        let unhandled = source
            .lines()
            .filter(|line| !line.contains("recover_error") && !line.contains("error_done"))
            .collect::<Vec<_>>()
            .join("\n");
        write(root.path(), "child.bl", &unhandled);
        app.test_cases().unwrap();
    }

    #[test]
    fn scientific_notation_cannot_round_input_or_expectation_to_zero() {
        let root = project();
        write(
            root.path(),
            "money.bl",
            r#"namespace demo; version "1.0";
start_event paid { output price: Number; }
end_event saved { input price: Number; }
process pay {flow paid -> saved; bind paid.price -> saved.price;}"#,
        );
        let app = Project::load(root.path()).unwrap();
        let tiny = "0.00000000000000000000000000001e1";
        for (price, result) in [("1.1e1", "11"), (tiny, "0"), ("0", tiny)] {
            write(
                root.path(),
                "pay.test.bl",
                &format!(
                    r#"namespace demo; version "1.0";
test check {{process pay; input {{price:{price}}} expect completed {result};}}"#
                ),
            );
            if result == "11" {
                app.test_cases().unwrap();
            } else {
                let e = app
                    .test_cases()
                    .err()
                    .unwrap_or_else(|| panic!("{price} -> {result}"));
                assert!(
                    e.message.contains("input expects") || e.message.contains("end shape"),
                    "{e}"
                );
            }
        }
    }

    #[test]
    fn only_visible_cases_in_stable_order_without_changing_deployment() {
        let dir = project();
        let path = dir.path();
        let application = Project::load(path).unwrap();
        application.transpile().unwrap();
        let deployed = path.join(".blkit/src/lib.rs");
        let before = fs::read(&deployed).unwrap();
        for name in [
            "target/bad.test.bl",
            ".hidden/bad.test.bl",
            "z/.bad.test.bl",
            ".blkit/bad.test.bl",
            "ignored.mock.bl",
        ] {
            write(path, name, "TEST_ONLY_SENTINEL");
        }
        write(path, "z/z.test.bl", YES);
        write(path, "z/a.test.bl", &YES.replace("approves", "first"));
        write(path, "a.test.bl", &YES.replace("approves", "last"));
        let application = Project::load(path).unwrap();
        application.transpile().unwrap();
        assert_eq!(fs::read(&deployed).unwrap(), before);
        let cases = application.test_cases().unwrap();
        assert_eq!(
            cases.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["last", "first", "approves"]
        );
    }

    #[test]
    fn validate_before_filtering_with_relative_source_and_span() {
        let dir = project();
        let path = dir.path();
        write(path, "tests/a.test.bl", YES);
        let app = Project::load(path).unwrap();
        for (before, after) in [
            ("another", "approves"),
            ("1.0", "1"),
            ("approval;", "wrong;"),
            ("input {}", "input {extra:1}"),
            ("input {}", "input {} input {}"),
            ("input {}", ""),
            ("input {}", r#"timeout "0s"; input {}"#),
            ("input {}", r#"timeout "wrong"; input {}"#),
            ("review", "absent"),
            ("approved:true", "approved:1"),
            ("approved:true", ""),
            ("approved:true", "approved:true,approved:true"),
            ("completed true", "completed 1"),
            ("completed true", "business_error review"),
            ("expect completed true;", ""),
            ("expect completed true;", "expect failed; expect failed;"),
            ("test another", "start_event start {} test another"),
            (
                "expect completed true;",
                "expect completed true; expect calls review 0;",
            ),
        ] {
            write(
                path,
                "tests/b.test.bl",
                &YES.replace("approves", "another").replace(before, after),
            );
            let error = app
                .test_cases()
                .err()
                .unwrap_or_else(|| panic!("{before} -> {after}"));
            assert!(
                error.source_name.ends_with("tests/b.test.bl") && error.span.is_some(),
                "{error}"
            );
            assert!(error.message.contains("line"), "{error}");
        }
        write(path, "bad.bl", YES);
        assert!(Project::load(path).unwrap().transpile().is_err());
    }

    #[test]
    fn selected_mocks_must_be_unique_discoverable_and_contained() {
        let dir = project();
        let path = dir.path();
        write(
            path,
            "carrier.bl",
            include_str!("../../../examples/shipping_quote.bl"),
        );
        let example = r#"namespace shipping; version "1";
test quote {
    process quote_parcel;
    use_mock "../a.mock.bl";
    input {postcode:"0800",weight:4.2}
    expect completed {amount:16,currency:"AUD"};
    expect calls shipping_quote 3;
}"#;
        let mock = r#"namespace shipping; version "1";
mock shipping_quote { when {postcode:"0800"} respond {status:503,body:{}} }"#;
        write(path, "a.mock.bl", mock);
        write(path, "b.mock.bl", &mock.replace("503", "422"));
        write(path, "broken.mock.bl", "INVALID");
        write(path, "tests/a.test.bl", example);
        write(
            path,
            "tests/b.test.bl",
            &example
                .replace("test quote", "test other")
                .replace("a.mock", "b.mock"),
        );
        let app = Project::load(path).unwrap();
        let cases = app.test_cases().unwrap();
        assert_eq!(cases.len(), 2);
        assert_ne!(cases[0].script.fixtures, cases[1].script.fixtures);
        let external = tempfile::tempdir().unwrap();
        write(external.path(), "out.mock.bl", mock);
        let outside = external.path().join("out.mock.bl");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, path.join("out.mock.bl")).unwrap();
        for (before, after) in [
            ("../a.mock.bl", "../broken.mock.bl"),
            ("../a.mock.bl", "../missing.mock.bl"),
            ("../a.mock.bl", "../carrier.bl"),
            ("../a.mock.bl", "../out.mock.bl"),
            ("../a.mock.bl", outside.to_str().unwrap()),
            (
                "../a.mock.bl",
                r#"../a.mock.bl"; use_mock "../tests/../a.mock.bl"#,
            ),
            ("weight:4.2", "weight:null"),
            ("weight:4.2", "weight:\"4.2\""),
            ("amount:16", "amount:\"16\""),
            ("amount:16,", ""),
            ("shipping_quote 3", "shipping_quote -1"),
            ("shipping_quote 3", "shipping_quote 1.1"),
            (
                "shipping_quote 3",
                "shipping_quote 3; expect calls shipping_quote 3",
            ),
        ] {
            write(path, "tests/a.test.bl", &example.replace(before, after));
            let error = app.test_cases().err().unwrap_or_else(|| panic!("{after}"));
            assert!(error.span.is_some(), "{error}");
        }
        write(
            path,
            "tests/a.test.bl",
            &example.replace(r#"use_mock "../a.mock.bl";"#, ""),
        );
        assert_eq!(app.test_cases().unwrap()[0].script.fixtures, "[]");
    }
}
