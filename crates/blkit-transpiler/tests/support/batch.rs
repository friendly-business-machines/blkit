//! Compile compatible generated cases together, with the original libtest names.
//! A filtered run only builds the requested cases. Each source gets its own
//! module so names and imports cannot accidentally satisfy another consumer.
use super::{NEXT, test_cargo, transpile};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    sync::{OnceLock, atomic::Ordering},
};

type Test = (&'static str, fn());
pub(super) type Failures = HashMap<&'static str, String>;

struct Consumer {
    graph: bool,
    source: String,
}

thread_local! {
    static COLLECTING: RefCell<Option<Vec<Consumer>>> = const { RefCell::new(None) };
}

pub(super) fn compile_and_test(source: &str, assertion: &str) {
    submit(false, transpile(source).unwrap(), assertion);
}

pub(super) fn compile_and_test_graph(source: &str, assertion: &str) {
    submit(true, transpile(source).unwrap(), assertion);
}

#[path = "../../../../tools/test-support/replay.rs"]
mod replay;

pub(super) fn check_replay(task: &str, source: &str, assertion: &str) {
    submit(
        true,
        replay::guard(transpile(source).unwrap(), task),
        assertion,
    );
}

fn submit(graph: bool, generated: String, assertion: &str) {
    let (attribute, modifier, wait) = if graph {
        ("tokio::test", "async", ".await")
    } else {
        ("test", "", "")
    };
    let source = format!(
        r#"{generated}
mod checks {{
    use ::blkit_core as blkit;
    use super::*;
    {modifier} fn __blkit_assertions() {{ {assertion} }}
    #[{attribute}]
    {modifier} fn behavior() {{
        __blkit_assertions(){wait};
        ::std::fs::write(file!().to_owned() + ".ok", []).unwrap();
    }}
}}"#
    );
    COLLECTING.with_borrow_mut(|cases| {
        if let Some(cases) = cases {
            cases.push(Consumer { graph, source });
        } else {
            // Lifecycle and recursion probes require standalone consumers.
            let failures = compile(graph, &[("standalone", source)]);
            assert!(failures.is_empty(), "{failures:?}");
        }
    });
}

pub(super) fn check(name: &'static str, tests: &[Test], cache: &'static OnceLock<Failures>) {
    // Only batch unfiltered runs. In particular --skip and --exact must never
    // execute an unselected sibling. Also handle nextest's process-per-test runs.
    if !std::env::args().skip(1).all(|arg| {
        arg.starts_with("--test-threads=")
            || matches!(arg.as_str(), "--nocapture" | "--quiet" | "-q")
    }) {
        let (_, test) = tests.iter().find(|t| t.0 == name).unwrap();
        test();
        return;
    }
    if let Some(error) = cache.get_or_init(|| run(tests)).get(name) {
        panic!("{error}");
    }
}

fn run(tests: &[Test]) -> Failures {
    let mut failures = Failures::new();
    let (mut decisions, mut graphs) = (Vec::new(), Vec::new());
    for &(name, test) in tests {
        COLLECTING.set(Some(Vec::new()));
        let result = std::panic::catch_unwind(test);
        let consumers = COLLECTING.take().unwrap();
        if let Err(error) = result {
            let reason = error
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| error.downcast_ref::<&str>().copied())
                .unwrap_or("test panicked");
            failures.insert(name, reason.to_owned());
            continue;
        }
        for case in consumers {
            let cases = if case.graph {
                &mut graphs
            } else {
                &mut decisions
            };
            cases.push((name, case.source));
        }
    }
    for (graph, cases) in [(false, decisions), (true, graphs)] {
        for chunk in cases.chunks(24) {
            failures.extend(compile(graph, chunk));
        }
    }
    failures
}

fn project(graph: bool) -> tempfile::TempDir {
    let name = format!(
        "blkit_generated_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let temp = tempfile::Builder::new()
        .prefix(&format!("{name}_"))
        .tempdir_in(test_cargo::scratch())
        .unwrap();
    let directory = temp.path();
    let src = directory.join("src");
    fs::create_dir(&src).unwrap();
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../blkit-core");
    // Match the generated crate's dependency features so Cargo can reuse
    // the same minimal core build. Only graph tests need the local runtime.
    let (features, runtime) = if graph {
        (
            r#"["worker", "local-persistence"]"#,
            r#"tokio = { version = "1", features = ["macros", "rt-multi-thread", "time"] }"#,
        )
    } else {
        ("[]", "")
    };
    let manifest = directory.join("Cargo.toml");
    fs::write(
        &manifest,
        format!(
            r#"[package]
name = "{name}"
version = "0.0.0"
edition = "2024"
[dependencies]
blkit-core = {{ path = {core:?}, default-features = false, features = {features} }}
rust_decimal = {{ version = "1.39", features = ["serde-str"] }}
serde = {{ version = "1", features = ["derive"] }}
chrono = {{ version = "0.4", features = ["serde"] }}
serde_json = "1"
{runtime}
"#
        ),
    )
    .unwrap();
    temp
}

pub(super) fn rejected_consumer(source: &str, body: &str) -> String {
    let temp = project(false);
    let manifest = temp.path().join("Cargo.toml");
    fs::write(
        temp.path().join("src/lib.rs"),
        format!(
            "{}\nfn wrong_argument() {{ {body} }}",
            transpile(source).unwrap()
        ),
    )
    .unwrap();
    let result = test_cargo::disposable()
        .args(["test", "--lib", "--offline", "--manifest-path"])
        .arg(manifest)
        .output()
        .unwrap();
    assert!(!result.status.success(), "Rust accepted {body}");
    String::from_utf8(result.stderr).unwrap()
}

fn compile(graph: bool, cases: &[(&'static str, String)]) -> Failures {
    let temp = project(graph);
    let manifest = temp.path().join("Cargo.toml");
    let src = temp.path().join("src");
    let mut lib = String::new();
    let mut receipts = Vec::new();
    for (index, (test, source)) in cases.iter().enumerate() {
        let module = format!("{test}_{index}");
        lib.push_str(&format!("pub mod {module};\n"));
        fs::write(src.join(format!("{module}.rs")), source).unwrap();
        receipts.push((*test, src.join(format!("{module}.rs.ok"))));
    }
    fs::write(src.join("lib.rs"), lib).unwrap();
    let result = test_cargo::disposable()
        .args(["test", "--lib", "--offline", "--manifest-path"])
        .arg(&manifest)
        .args(["--", "--test-threads=1"])
        .output()
        .unwrap();
    let failed = failed_cases(result.status.success(), &receipts);
    if failed.is_empty() {
        temp.close().unwrap();
        return Failures::new();
    }
    let directory = temp.keep();
    let message = format!(
        "generated consumer failed in {}:\n{}\n{}",
        directory.display(),
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let first = failed[0];
    let mut failures: Failures = failed
        .into_iter()
        .map(|name| {
            (
                name,
                format!(
                    "generated batch failed, see {first} and {}",
                    directory.display()
                ),
            )
        })
        .collect();
    failures.insert(first, message);
    failures
}

fn failed_cases(
    success: bool,
    receipts: &[(&'static str, std::path::PathBuf)],
) -> Vec<&'static str> {
    let missing: Vec<_> = receipts
        .iter()
        .filter(|(_, file)| !file.is_file())
        .map(|(test, _)| *test)
        .collect();
    if !success && missing.is_empty() {
        // A guard or cleanup error must fail the batch even after all checks ran.
        return receipts.iter().map(|(test, _)| *test).collect();
    }
    missing
}

#[test]
fn requires_all_receipts_and_successful_guard() {
    let temp = tempfile::tempdir().unwrap();
    let receipts = [
        ("one", temp.path().join("first.ok")),
        ("two", temp.path().join("second.ok")),
        ("two", temp.path().join("third.ok")),
    ];
    fs::write(&receipts[0].1, []).unwrap();
    fs::write(&receipts[1].1, []).unwrap();
    assert_eq!(failed_cases(true, &receipts), ["two"]);
    fs::write(&receipts[2].1, []).unwrap();
    assert!(failed_cases(true, &receipts).is_empty());
    assert_eq!(failed_cases(false, &receipts), ["one", "two", "two"]);
}

// Each wrapper consults the same batch result but reports only its own failures.
macro_rules! batch {
    ($group:ident; $(#[test] fn $name:ident() $body:block)+) => {
        fn $group(case: &'static str) {
            $(fn $name() $body)+
            static RESULTS: std::sync::OnceLock<batch::Failures> = std::sync::OnceLock::new();
            batch::check(case, &[$((stringify!($name), $name)),+], &RESULTS);
        }
        $(#[test] fn $name() { $group(stringify!($name)); })+
    };
}
