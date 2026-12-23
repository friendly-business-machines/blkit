//! Test-owned generated remote packages; nested builds inherit Cargo target/profile controls.
#[path = "fixture.rs"]
mod fixture;
#[path = "cargo.rs"]
mod test_cargo;
use fixture::Fixture;

use blkit_transpiler::project::Project;
use std::{fs, path::PathBuf};

pub struct Generated {
    pub root: PathBuf,
    fixture: Fixture,
    package: PathBuf,
    pub name: String,
    pub build_target: &'static str,
}

impl Generated {
    pub fn new(target: &'static str) -> Self {
        Self::with_source(
            target,
            "namespace orders; version \"1\"; start_event start { output value: Number; } end_event done { input result: Number; } process route { flow start -> done; bind start.value -> done.result; }",
        )
    }

    pub fn with_source(target: &'static str, source: &str) -> Self {
        let fixture = Fixture::new(&format!("remote_{}", target.replace('-', "_")));
        let root = fixture.to_path_buf();
        let name = root.file_name().unwrap().to_str().unwrap().to_owned();
        fs::write(
            root.join("blkit.toml"),
            format!(
                "[project]\nname = {name:?}\nblkit = \"0.1.0\"\nbuild_target = {target:?}\n{}",
                if target == "api-worker" {
                    "persistence = \"remote\"\n"
                } else {
                    ""
                }
            ),
        )
        .unwrap();
        if target != "api-only" {
            fs::write(root.join("route.bl"), source).unwrap();
        }
        Project::load(&root).unwrap().transpile().unwrap();
        let package = root.join(".blkit");
        Self {
            fixture,
            root,
            package,
            name,
            build_target: target,
        }
    }

    pub fn build(&self, api_member: bool) -> PathBuf {
        self.fixture.build_manifest();
        let package = if api_member {
            self.package.join("api")
        } else {
            self.package.clone()
        };
        let output = test_cargo::command()
            .args(["build", "--offline", "--manifest-path"])
            .arg(package.join("Cargo.toml"))
            .output()
            .unwrap();
        fs::create_dir_all(self.root.join("logs")).unwrap();
        let log = self.root.join(format!("logs/build-{api_member}.log"));
        fs::write(&log, [&output.stdout[..], &output.stderr[..]].concat()).unwrap();
        assert!(
            output.status.success(),
            "generated build failed; log: {}",
            log.display()
        );
        let tree = test_cargo::command()
            .args([
                "tree",
                "--offline",
                "--edges",
                "normal",
                "--prefix",
                "none",
                "--manifest-path",
            ])
            .arg(package.join("Cargo.toml"))
            .output()
            .unwrap();
        assert!(tree.status.success());
        let tree = String::from_utf8(tree.stdout).unwrap();
        let tree_log = log.with_extension("tree.log");
        fs::write(&tree_log, &tree).unwrap();
        for forbidden in ["blkit-cli", "blkit-transpiler", "chumsky", "logos", "turso"] {
            assert!(
                !tree
                    .lines()
                    .any(|line| line.starts_with(&format!("{forbidden} v"))),
                "unexpected {forbidden}; {}",
                tree_log.display()
            );
        }
        let api_only = api_member || self.build_target == "api-only";
        let combined = self.build_target == "api-worker";
        if !api_only && !combined {
            assert!(
                !tree.lines().any(|line| line.starts_with("axum v")),
                "worker acquired HTTP server dependencies"
            );
        }
        if api_only {
            assert!(
                !package.join("src/lib.rs").exists(),
                "API links generated definitions"
            );
            assert!(
                !fs::read_to_string(package.join("Cargo.toml"))
                    .unwrap()
                    .contains("\"worker\"")
            );
            assert!(
                !tree.lines().any(|line| line.starts_with("opentelemetry")),
                "API acquired worker logging dependencies"
            );
        }
        let target = test_cargo::target();
        target.join("debug")
    }
}
