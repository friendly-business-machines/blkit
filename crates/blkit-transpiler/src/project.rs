use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{DocumentMut, Item};

use crate::{
    Program, codegen, compiler,
    graph::{NodeKind, PeerKind},
    identifier, type_ref, validate,
};

pub use crate::compiler::ExternalTask;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Production,
    Mock,
    Test,
}

#[derive(Clone, Copy, Default)]
struct Services {
    http: bool,
    ai: bool,
}

#[derive(Debug)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub build_target: String,
    pub persistence: Option<String>,
    pub sources: Vec<PathBuf>,
    pub dependencies: BTreeMap<String, Dependency>,
}

#[derive(Debug)]
pub struct Dependency {
    pub version: String,
    pub path: Option<PathBuf>,
}

impl Project {
    pub fn load(root: &Path) -> Result<Self, String> {
        let root = root
            .canonicalize()
            .map_err(|e| format!("{}: {e}", root.display()))?;
        let text =
            fs::read_to_string(root.join("blkit.toml")).map_err(|e| format!("blkit.toml: {e}"))?;
        let manifest = text
            .parse::<DocumentMut>()
            .map_err(|e| format!("blkit.toml: {e}"))?;
        for (key, _) in manifest.iter() {
            if !matches!(key, "project" | "dependencies") {
                return Err(format!("unknown blkit.toml section: {key}"));
            }
        }
        let project = manifest
            .get("project")
            .and_then(Item::as_table)
            .ok_or("missing [project] section")?;
        for (key, _) in project.iter() {
            if !matches!(key, "name" | "blkit" | "build_target" | "persistence") {
                return Err(format!("unexpected project field: {key}"));
            }
        }
        let field = |name: &str| {
            project
                .get(name)
                .and_then(Item::as_str)
                .ok_or_else(|| format!("missing or invalid project.{name}"))
        };
        let name = field("name")?.to_owned();
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err("invalid project.name".into());
        }
        if field("blkit")? != env!("CARGO_PKG_VERSION") {
            return Err(format!(
                "blkit version mismatch: expected {}",
                env!("CARGO_PKG_VERSION")
            ));
        }
        let build_target = field("build_target")?;
        if !matches!(
            build_target,
            "crate"
                | "worker"
                | "server"
                | "api-only"
                | "api-worker"
                | "api-worker-split"
                | "worker-only"
        ) {
            return Err(format!("invalid build_target: {build_target}"));
        }
        let persistence = project
            .get("persistence")
            .map(|item| item.as_str().ok_or("invalid persistence"))
            .transpose()?;
        if build_target == "api-worker" {
            if !matches!(persistence, Some("local" | "remote")) {
                return Err("api-worker requires persistence = \"local\" or \"remote\"".into());
            }
        } else if persistence.is_some() {
            return Err(format!("persistence is not supported by {build_target}"));
        }
        let mut dependencies = BTreeMap::new();
        if let Some(deps) = manifest.get("dependencies") {
            let deps = deps.as_table().ok_or("invalid [dependencies]")?;
            for (name, item) in deps.iter() {
                let (version, path) = if let Some(version) = item.as_str() {
                    (version, None)
                } else if let Some(table) = item.as_inline_table() {
                    if table
                        .iter()
                        .any(|(key, _)| !matches!(key, "version" | "path"))
                    {
                        return Err(format!("invalid dependency {name} fields"));
                    }
                    (
                        table
                            .get("version")
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| format!("invalid dependency {name} version"))?,
                        table
                            .get("path")
                            .map(|v| {
                                v.as_str()
                                    .map(PathBuf::from)
                                    .ok_or_else(|| format!("invalid dependency {name} path"))
                            })
                            .transpose()?,
                    )
                } else {
                    return Err(format!("invalid dependency {name} version"));
                };
                if !identifier(name)
                    || version.is_empty()
                    || path.as_ref().is_some_and(|p| p.as_os_str().is_empty())
                {
                    return Err(format!("invalid dependency {name} version or path"));
                }
                dependencies.insert(
                    name.into(),
                    Dependency {
                        version: version.into(),
                        path,
                    },
                );
            }
        }
        let mut sources = Vec::new();
        discover(&root, &mut sources, |name| !is_fixture(name)).map_err(|e| e.to_string())?;
        sources.sort();
        if sources.is_empty() && build_target != "api-only" {
            return Err("no .bl files found in project".into());
        }
        Ok(Self {
            root,
            name,
            build_target: build_target.into(),
            persistence: persistence.map(str::to_owned),
            sources,
            dependencies,
        })
    }

    pub fn extensions(&self) -> Result<BTreeMap<String, ExternalTask>, String> {
        if self.dependencies.is_empty() {
            return Ok(BTreeMap::new());
        }
        let package = self.root.join(".blkit");
        let mut command = std::process::Command::new("cargo");
        command
            .args(["metadata", "--format-version", "1", "--manifest-path"])
            .arg(package.join("Cargo.toml"));
        if package.join("Cargo.lock").exists() {
            command.arg("--locked");
        }
        let metadata = command
            .output()
            .map_err(|e| format!("cargo metadata: {e}"))?;
        if !metadata.status.success() {
            return Err(format!(
                "cargo metadata failed: {}",
                String::from_utf8_lossy(&metadata.stderr)
            ));
        }
        let data: serde_json::Value =
            serde_json::from_slice(&metadata.stdout).map_err(|e| e.to_string())?;
        let root = data
            .pointer("/resolve/root")
            .and_then(|v| v.as_str())
            .ok_or("missing Cargo root package")?;
        let nodes = data
            .pointer("/resolve/nodes")
            .and_then(|v| v.as_array())
            .ok_or("missing Cargo dependency graph")?;
        let deps = nodes
            .iter()
            .find(|n| n.get("id").and_then(|v| v.as_str()) == Some(root))
            .and_then(|n| n.get("deps"))
            .and_then(|v| v.as_array())
            .ok_or("missing direct Cargo dependencies")?;
        let packages = data
            .get("packages")
            .and_then(|v| v.as_array())
            .ok_or("missing Cargo packages")?;
        let mut tasks = BTreeMap::new();
        for name in self.dependencies.keys() {
            let id = deps
                .iter()
                .find(|d| d.get("name").and_then(|v| v.as_str()) == Some(name))
                .and_then(|d| d.get("pkg"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("unresolved dependency {name}"))?;
            let manifest = packages
                .iter()
                .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
                .and_then(|p| p.get("manifest_path"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("missing Cargo package for {name}"))?;
            let descriptor = Path::new(manifest)
                .parent()
                .ok_or("invalid Cargo manifest path")?
                .join("blkit-tasks.toml");
            let text = fs::read_to_string(&descriptor)
                .map_err(|e| format!("{name}: {}: {e}", descriptor.display()))?;
            let document = text
                .parse::<DocumentMut>()
                .map_err(|e| format!("{name}: blkit-tasks.toml: {e}"))?;
            if document.iter().any(|(key, _)| key != "tasks") {
                return Err(format!("{name}: unknown blkit-tasks.toml field"));
            }
            let entries = document
                .get("tasks")
                .and_then(Item::as_array_of_tables)
                .ok_or_else(|| format!("{name}: missing [[tasks]] in blkit-tasks.toml"))?;
            for entry in entries {
                if entry
                    .iter()
                    .any(|(key, _)| !matches!(key, "name" | "function" | "input" | "output"))
                {
                    return Err(format!("{name}: invalid task descriptor field"));
                }
                let field = |key: &str| {
                    entry
                        .get(key)
                        .and_then(Item::as_str)
                        .ok_or_else(|| format!("{name}: invalid task {key} in blkit-tasks.toml"))
                };
                let task_name = field("name")?;
                let function = field("function")?;
                if !identifier(task_name) || !function.split("::").all(identifier) {
                    return Err(format!(
                        "{name}.{task_name}: invalid task function or name {function}"
                    ));
                }
                let input =
                    type_ref(field("input")?).map_err(|e| format!("{name}.{task_name}: {e}"))?;
                let output =
                    type_ref(field("output")?).map_err(|e| format!("{name}.{task_name}: {e}"))?;
                let qualified = format!("{name}.{task_name}");
                if tasks
                    .insert(
                        qualified.clone(),
                        ExternalTask {
                            function: function.into(),
                            input,
                            output,
                        },
                    )
                    .is_some()
                {
                    return Err(format!("duplicate task {qualified}"));
                }
            }
        }
        Ok(tasks)
    }

    pub fn programs(&self) -> Result<Vec<Program>, String> {
        self.programs_diagnostic()
            .map_err(|error| error.to_string())
    }

    pub(crate) fn programs_diagnostic(&self) -> Result<Vec<Program>, compiler::CompilerError> {
        type ProjectGroup = (Program, BTreeMap<String, PathBuf>, Vec<(PathBuf, String)>);
        let mut groups: BTreeMap<(String, String), ProjectGroup> = BTreeMap::new();
        for path in &self.sources {
            let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let parsed = compiler::parse_source(&text, &path.to_string_lossy())?.program;
            let key = (parsed.namespace.clone(), parsed.version.clone());
            let names = parsed
                .records
                .iter()
                .map(|d| &d.name)
                .chain(parsed.enums.iter().map(|d| &d.name))
                .chain(parsed.tasks.iter().map(|d| &d.name))
                .chain(parsed.decisions.iter().map(|d| &d.name))
                .chain(parsed.http_services.keys())
                .chain(&parsed.ai_services)
                .chain(parsed.peer_nodes.iter().map(|d| &d.name))
                .chain(parsed.processes.iter().map(|d| &d.name));
            match groups.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let origins = names.map(|name| (name.clone(), path.clone())).collect();
                    entry.insert((parsed, origins, vec![(path.clone(), text)]));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let (merged, origins, paths) = entry.get_mut();
                    for name in names {
                        if let Some(previous) = origins.insert(name.clone(), path.clone()) {
                            return Err(format!(
                                "duplicate declaration {name}: {} and {}",
                                previous.display(),
                                path.display()
                            )
                            .into());
                        }
                    }
                    paths.push((path.clone(), text));
                    merged.records.extend(parsed.records);
                    merged.enums.extend(parsed.enums);
                    merged.tasks.extend(parsed.tasks);
                    merged.decisions.extend(parsed.decisions);
                    merged.http_services.extend(parsed.http_services);
                    merged.ai_services.extend(parsed.ai_services);
                    merged.peer_nodes.extend(parsed.peer_nodes);
                    merged.boundaries.extend(parsed.boundaries);
                    merged.processes.extend(parsed.processes);
                }
            }
        }
        let needs_extensions = groups.values().any(|(program, _, _)| {
            program
                .processes
                .iter()
                .filter_map(|process| process.named_graph.as_ref())
                .flat_map(|graph| &graph.nodes)
                .any(|node| match &node.kind {
                    NodeKind::Task { task, .. }
                    | NodeKind::MultiInstance { task, .. }
                    | NodeKind::TaskLoop { task, .. } => task.contains('.'),
                    _ => false,
                })
        });
        let extensions = if needs_extensions {
            self.prepare_manifest(Mode::Production, Services::default())?;
            self.extensions()?
        } else {
            BTreeMap::new()
        };
        let mut programs = Vec::new();
        let mut services = BTreeMap::new();
        for (_, (mut program, _, paths)) in groups {
            for task in program
                .processes
                .iter()
                .filter_map(|p| p.named_graph.as_ref())
                .flat_map(|g| &g.nodes)
                .filter_map(|n| match &n.kind {
                    NodeKind::Task { task, .. }
                    | NodeKind::MultiInstance { task, .. }
                    | NodeKind::TaskLoop { task, .. }
                        if task.contains('.') =>
                    {
                        Some(task)
                    }
                    _ => None,
                })
            {
                if let Some(definition) = extensions.get(task) {
                    program
                        .external_tasks
                        .insert(task.clone(), definition.clone());
                }
            }
            validate(&program).map_err(|error| {
                let sources: Vec<_> = paths
                    .iter()
                    .map(|(path, text)| (path.to_string_lossy().into_owned(), text.as_str()))
                    .collect();
                compiler::validation_error(
                    error,
                    &program,
                    sources.iter().map(|(name, text)| (name.as_str(), *text)),
                )
            })?;
            for (name, bearer) in &program.http_services {
                if services
                    .insert(name.clone(), *bearer)
                    .is_some_and(|previous| previous != *bearer)
                {
                    return Err(format!(
                        "conflicting HTTP authentication for {name} in {}",
                        paths[0].0.display()
                    )
                    .into());
                }
            }
            programs.push(program);
        }
        Ok(programs)
    }

    pub fn transpile(&self) -> Result<(), String> {
        self.transpile_diagnostic()
            .map_err(|error| error.to_string())
    }

    pub fn transpile_diagnostic(&self) -> Result<(), compiler::CompilerError> {
        self.generate().map(|_| ())
    }

    pub fn update(&self) -> Result<(), String> {
        // Explicit updates must resolve new requirements before reading locked extension metadata.
        let package = self.prepare_manifest(Mode::Production, self.services(&self.programs()?))?;
        let result = std::process::Command::new("cargo")
            .args(["update", "--manifest-path"])
            .arg(package.join("Cargo.toml"))
            .output()
            .map_err(|e| format!("running cargo update: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "cargo update failed:\n{}\n{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(())
    }

    fn services(&self, programs: &[Program]) -> Services {
        let mut services = Services::default();
        if matches!(self.build_target.as_str(), "api-only" | "crate") {
            return services;
        }
        // Each child is compiled as a definition in its own right.
        for program in programs {
            let used: std::collections::HashSet<_> = program
                .processes
                .iter()
                .filter_map(|p| p.source_graph.as_ref())
                .flat_map(|g| g.flows.iter().map(|(_, target)| target))
                .collect();
            for peer in program.peer_nodes.iter().filter(|p| used.contains(&p.name)) {
                match &peer.kind {
                    PeerKind::Http(_) => services.http = true,
                    PeerKind::Ai(_) => services.ai = true,
                    _ => {}
                }
            }
        }
        services
    }

    /// Generate an isolated local application under a caller-owned temporary directory.
    /// Return the generated package name for use with shared Cargo targets.
    pub fn write_mock_runner(
        mut self,
        directory: &Path,
    ) -> Result<String, compiler::CompilerError> {
        let mut paths = Vec::new();
        discover(&self.root, &mut paths, |name| name.ends_with(".mock.bl"))
            .map_err(|error| error.to_string())?;
        paths.sort();
        let root = self.root.clone();
        let programs = self.isolate(directory)?;
        let fixtures = crate::mocks::compile_in(&programs, &paths, Some(&root))?;
        self.generate_application(&programs, Mode::Mock)?;
        fs::write(directory.join("fixtures.json"), fixtures).map_err(|error| error.to_string())?;
        Ok(self.name)
    }

    /// Validate the complete suite before selecting cases or generating a runner.
    pub fn write_test_runner(
        mut self,
        directory: &Path,
        filter: Option<&str>,
    ) -> Result<(String, Vec<crate::testing::TestCase>), compiler::CompilerError> {
        let root = self.root.clone();
        let programs = self.isolate(directory)?;
        let mut cases = crate::testing::compile(&root, &programs)?;
        if let Some(name) = filter {
            cases.retain(|case| case.name == name);
            if cases.is_empty() {
                return Err("no test case matches --case".into());
            }
        }
        self.generate_application(&programs, Mode::Test)?;
        Ok((self.name, cases))
    }

    fn isolate(&mut self, directory: &Path) -> Result<Vec<Program>, compiler::CompilerError> {
        if fs::read_dir(directory)
            .map_err(|error| error.to_string())?
            .next()
            .is_some()
        {
            return Err("the temporary project directory must be empty".into());
        }
        for dependency in self.dependencies.values_mut() {
            if let Some(path) = &mut dependency.path {
                *path = self.root.join(&*path);
            }
        }
        self.name = directory
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| identifier(name))
            .ok_or("invalid temporary package name")?
            .to_ascii_lowercase();
        self.root = directory.to_owned();
        self.build_target = "server".into();
        self.persistence = None;
        let programs = self.programs_diagnostic()?;
        if !programs.iter().any(|program| !program.processes.is_empty()) {
            return Err("no executable processes found in project".into());
        }
        Ok(programs)
    }

    fn generate(&self) -> Result<PathBuf, compiler::CompilerError> {
        if self.build_target == "api-only" {
            self.programs_diagnostic()?;
            let package = self.prepare_manifest(Mode::Production, Services::default())?;
            let source = package.join("src");
            let bin = source.join("bin");
            fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
            for entry in fs::read_dir(&source).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "lib.rs" || (name.starts_with("scope_") && name.ends_with(".rs")) {
                    fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                }
            }
            let active = format!("{}-api.rs", self.name);
            for entry in fs::read_dir(&bin).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name == active && entry.file_type().map_err(|e| e.to_string())?.is_file() {
                    continue;
                }
                if name.ends_with("-worker.rs")
                    || name.ends_with("-server.rs")
                    || name.ends_with("-api.rs")
                {
                    fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
                }
            }
            write_generated(bin.join(active), API_SOURCE).map_err(|e| e.to_string())?;
            return Ok(package);
        }
        let programs = self.programs_diagnostic()?;
        self.generate_application(&programs, Mode::Production)
    }

    fn generate_application(
        &self,
        programs: &[Program],
        mode: Mode,
    ) -> Result<PathBuf, compiler::CompilerError> {
        let generated: Vec<_> = programs
            .iter()
            .map(codegen::generate)
            .collect::<Result<_, _>>()?;
        let mut services = self.services(programs);
        // Offline suites may select a mock for a declared but unreachable peer.
        if mode != Mode::Production {
            services.ai |= programs.iter().any(|p| {
                p.peer_nodes
                    .iter()
                    .any(|node| matches!(node.kind, PeerKind::Ai(_)))
            });
        }
        let package = self.prepare_manifest(mode, services)?;
        let source_dir = package.join("src");
        let mut lib = String::new();
        for (index, rust) in generated.into_iter().enumerate() {
            write_generated(source_dir.join(format!("scope_{index}.rs")), rust)
                .map_err(|e| e.to_string())?;
            lib.push_str(&format!("pub mod scope_{index};\n"));
        }
        lib.push_str("pub fn named_graph_definitions() -> Vec<blkit_core::compiled_graph::Executable> {\n    use blkit_core::compiled_graph::IntoExecutables;\n    let mut definitions = Vec::new();\n");
        for (index, program) in programs.iter().enumerate() {
            if program
                .processes
                .iter()
                .any(|p| p.named_graph.is_some() || p.source_graph.is_some())
            {
                lib.push_str(&format!(
                    "    definitions.extend(scope_{index}::named_graph_definitions().executables());\n"
                ));
            }
        }
        lib.push_str("    definitions\n}\n");
        write_generated(source_dir.join("lib.rs"), lib).map_err(|e| e.to_string())?;
        let bin_dir = source_dir.join("bin");
        fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
        let (source, name) = match (self.build_target.as_str(), self.persistence.as_deref()) {
            _ if mode == Mode::Test => (Some(TEST_SOURCE), "test"),
            _ if mode == Mode::Mock => (Some(MOCK_SOURCE), "mock"),
            ("worker" | "worker-only" | "api-worker-split", _) => (Some(WORKER_SOURCE), "worker"),
            ("server", _) | ("api-worker", Some("local")) => (
                Some(SERVER_SOURCE),
                if self.build_target == "server" {
                    "server"
                } else {
                    "api-worker"
                },
            ),
            ("api-worker", Some("remote")) => (Some(API_WORKER_SOURCE), "api-worker"),
            _ => (None, ""),
        };
        let active = source.map(|_| format!("{}-{}.rs", self.name, name));
        for entry in fs::read_dir(&bin_dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if active.as_deref() != Some(name.as_ref())
                && entry.file_type().map_err(|e| e.to_string())?.is_file()
                && (name.ends_with("-worker.rs")
                    || name.ends_with("-server.rs")
                    || name.ends_with("-api.rs")
                    || name.ends_with("-api-worker.rs"))
            {
                fs::remove_file(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        if let (Some(source), Some(active)) = (source, active) {
            write_generated(
                bin_dir.join(active),
                source
                    .replace(
                        "REMOTE_HTTP",
                        if services.http && mode == Mode::Production {
                            REMOTE_HTTP
                        } else {
                            ""
                        },
                    )
                    .replace(
                        "LOCAL_HTTP",
                        if services.http && mode == Mode::Production {
                            LOCAL_HTTP
                        } else {
                            ""
                        },
                    )
                    .replace("REMOTE_AI", if services.ai { REMOTE_AI } else { "" })
                    .replace("AI_COMBINED", if services.ai { AI_COMBINED } else { "" })
                    .replace("AI_SPLIT", if services.ai { AI_SPLIT } else { "" })
                    .replace("AI_LOCAL", if services.ai { AI_LOCAL } else { "" })
                    .replace("LOCAL_AI", if services.ai { LOCAL_AI } else { "" })
                    .replace("MOCK_AI", if services.ai { MOCK_AI } else { "" })
                    .replace("PROJECT_CRATE", &self.name.replace('-', "_")),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(package)
    }

    fn prepare_manifest(&self, mode: Mode, services: Services) -> Result<PathBuf, String> {
        let package = self.root.join(".blkit");
        let source_dir = package.join("src");
        fs::create_dir_all(&source_dir).map_err(|e| e.to_string())?;
        write_generated(package.join(".gitignore"), "*\n!.gitignore\n!Cargo.lock\n")
            .map_err(|e| e.to_string())?;
        let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../blkit-core");
        let local = local.canonicalize().unwrap_or(local);
        let mut features = match (self.build_target.as_str(), self.persistence.as_deref()) {
            ("api-only", _) => vec!["api-server", "remote-persistence", "attachment-cloud"],
            ("worker" | "worker-only", _) => {
                vec![
                    "worker",
                    "remote-persistence",
                    "logging",
                    "attachment-cloud",
                ]
            }
            ("server", _) | ("api-worker", Some("local")) => {
                vec![
                    "api-server",
                    "worker",
                    "local-persistence",
                    "logging",
                    "attachment-local",
                ]
            }
            ("api-worker", Some("remote")) => {
                vec![
                    "api-server",
                    "worker",
                    "remote-persistence",
                    "logging",
                    "attachment-cloud",
                ]
            }
            ("api-worker-split", _) => {
                vec![
                    "worker",
                    "remote-persistence",
                    "logging",
                    "attachment-cloud",
                ]
            }
            _ => vec![],
        };
        match mode {
            Mode::Production => {
                if services.http {
                    features.push("outbound-http")
                }
                if services.ai {
                    features.push("inference-worker")
                }
            }
            Mode::Mock | Mode::Test => {
                features.retain(|feature| *feature != "logging");
                features.push("mock-http");
                if services.ai {
                    features.push("mock-inference");
                }
            }
        }
        let mut manifest = format!(
            "[package]\nname = {:?}\nversion = \"0.0.0\"\nedition = \"2024\"\n[dependencies]\nblkit-core = {{ version = \"={}\", {}default-features = false, features = {:?} }}\n",
            self.name,
            env!("CARGO_PKG_VERSION"),
            if local.join("Cargo.toml").exists() {
                format!(
                    "path = {:?}, ",
                    local.to_str().ok_or("non-UTF-8 blkit-core source path")?
                )
            } else {
                String::new()
            },
            features
        );
        if self.build_target != "api-only" {
            manifest.push_str("rust_decimal = { version = \"1.39\", features = [\"serde-str\"] }\nchrono = { version = \"0.4\", features = [\"serde\"] }\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n");
        }
        if self.build_target != "crate" {
            manifest.push_str("tokio = { version = \"1\", features = [\"macros\", \"rt-multi-thread\", \"time\", \"net\"] }\n");
        }
        if matches!(
            self.build_target.as_str(),
            "server" | "api-only" | "api-worker"
        ) {
            manifest.push_str("axum = \"0.8\"\n");
        }
        for (name, dependency) in self
            .dependencies
            .iter()
            .filter(|_| self.build_target != "api-only")
        {
            if matches!(name.as_str(), "blkit" | "blkit-core")
                || matches!(
                    name.as_str(),
                    "rust_decimal" | "chrono" | "serde" | "serde_json" | "tokio" | "axum"
                )
            {
                return Err(format!("dependency {name} conflicts with generated crate"));
            }
            if let Some(path) = &dependency.path {
                let path = if path.is_absolute() {
                    path.clone()
                } else {
                    Path::new("..").join(path)
                };
                manifest.push_str(&format!(
                    "{name} = {{ version = {:?}, path = {:?} }}\n",
                    dependency.version,
                    path.to_str().ok_or("non-UTF-8 dependency path")?
                ));
            } else {
                manifest.push_str(&format!("{name} = {:?}\n", dependency.version));
            }
        }
        if self.build_target == "api-worker-split" {
            manifest.push_str("\n[workspace]\nmembers = [\"api\"]\nresolver = \"2\"\n");
            let api_source = package.join("api/src");
            fs::create_dir_all(&api_source).map_err(|e| e.to_string())?;
            let core_path = if local.join("Cargo.toml").exists() {
                format!(
                    "path = {:?}, ",
                    local.to_str().ok_or("non-UTF-8 blkit-core source path")?
                )
            } else {
                String::new()
            };
            write_generated(package.join("api/Cargo.toml"), format!(
                "[package]\nname = {:?}\nversion = \"0.0.0\"\nedition = \"2024\"\n[dependencies]\nblkit-core = {{ version = \"={}\", {core_path}default-features = false, features = [\"api-server\", \"remote-persistence\", \"attachment-cloud\"] }}\ntokio = {{ version = \"1\", features = [\"macros\", \"rt-multi-thread\", \"time\", \"net\"] }}\naxum = \"0.8\"\n",
                format!("{}-api", self.name), env!("CARGO_PKG_VERSION")
            )).map_err(|e| e.to_string())?;
            write_generated(api_source.join("main.rs"), API_SOURCE).map_err(|e| e.to_string())?;
        }
        write_generated(package.join("Cargo.toml"), manifest).map_err(|e| e.to_string())?;
        if self.build_target != "api-only" && !source_dir.join("lib.rs").exists() {
            write_generated(source_dir.join("lib.rs"), "").map_err(|e| e.to_string())?;
        }
        Ok(package)
    }
}

// Keep Cargo's input timestamps stable on a no-op transpile.
fn write_generated(path: PathBuf, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    if path.symlink_metadata().is_ok_and(|metadata| {
        metadata.is_file() && metadata.len() == contents.as_ref().len() as u64
    }) && fs::read(&path).is_ok_and(|previous| previous == contents.as_ref())
    {
        return Ok(());
    }
    fs::write(path, contents)
}

const AI_COMBINED: &str = r#"let definitions=ai.with_reader(blkit_core::attachment_reader::AttachmentReader::remote(worker_store.clone(),_worker_attachments)).install(definitions).await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;"#;
const AI_SPLIT: &str = r#"let definitions=ai.with_reader(blkit_core::attachment_reader::AttachmentReader::remote(store.clone(),_attachments)).install(definitions).await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;"#;
const AI_LOCAL: &str = r#"let definitions=ai.with_reader(blkit_core::attachment_reader::AttachmentReader::local(store.clone(),attachments.clone())).install(definitions).await.map_err(|_|"invalid AI file storage")?;"#;
const REMOTE_AI: &str = r#"let ai = blkit_core::inference::worker::remote(&definitions,&config)
        .map_err(|error| { eprintln!("{error}"); ExecutableError::operation(ExecutableOperation::Worker) })?;"#;
const LOCAL_AI: &str = r#"let ai = blkit_core::inference::worker::live(&definitions,env_file)
        .map_err(|error| { eprintln!("{error}"); "invalid AI service configuration" })?;"#;
const REMOTE_HTTP: &str = r#"let definitions = blkit_core::outbound::with_remote_config(definitions, &config)
        .map_err(|error| { eprintln!("{error}"); ExecutableError::operation(ExecutableOperation::Worker) })?;"#;
const LOCAL_HTTP: &str = r#"let definitions = blkit_core::outbound::with_live(definitions, env_file)
        .map_err(|error| { eprintln!("{error}"); "invalid HTTP service configuration" })?;"#;

const API_SOURCE: &str = r#"use std::{env, sync::Arc, time::Duration};
use blkit_core::{attachment_store::{AttachmentRole, AttachmentStore, RemoteAttachmentConfig}, distributed::DistributedControl, postgres_config::{DatabaseRole, EffectivePostgresConfig}, remote_executable::{ExecutableError, ExecutableOperation, RemoteArgs, RemoteExecutable}, server::router_distributed_with_attachments};

#[tokio::main]
async fn main() -> Result<(), ExecutableError> {
    let mode = RemoteExecutable::Api;
    let Some(args) = RemoteArgs::parse(mode, env::args_os().skip(1))? else {
        println!("{}", mode.usage());
        return Ok(());
    };
    let config = EffectivePostgresConfig::from_env(args.env_file.as_deref())?;
    let options = config.connection_options()?;
    let database = config.resolve_role(DatabaseRole::Api, &options)?;
    let pool_max = config.api_pool_max()?;
    let attachment_config = RemoteAttachmentConfig::from_lookup(|name| config.get(name).map(|value| value.map(str::to_owned)))
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    if let Some(warning) = options.warning() { eprintln!("{warning}"); }
    let attachments = AttachmentStore::remote_with_config(AttachmentRole::Api, &attachment_config).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    let store = database.connect_store(pool_max).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Database))?;
    let control = Arc::new(DistributedControl::new(store));
    let reconciler = control.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(100));
        loop {
            interval.tick().await;
            if reconciler.reconcile_once().await.is_err() {
                eprintln!("claim reconciliation failed");
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(&args.bind).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Bind))?;
    axum::serve(listener, router_distributed_with_attachments(control, attachments)).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Serve))?;
    Ok(())
}
"#;

const API_WORKER_SOURCE: &str = r#"use std::{env, sync::Arc, time::Duration};
use blkit_core::{attachment_store::{AttachmentRole, AttachmentStore, RemoteAttachmentConfig}, distributed::{DistributedControl, DistributedWorker}, logging, postgres_config::EffectivePostgresConfig, remote_executable::{ExecutableError, ExecutableOperation, RemoteArgs, RemoteExecutable}, server::router_distributed_with_attachments};

#[tokio::main]
async fn main() -> Result<(), ExecutableError> {
    let mode = RemoteExecutable::Combined;
    let Some(args) = RemoteArgs::parse(mode, env::args_os().skip(1))? else {
        println!("{}", mode.usage());
        return Ok(());
    };
    let config = EffectivePostgresConfig::from_env(args.env_file.as_deref())?;
    let options = config.connection_options()?;
    let (api_database, worker_database) = config.resolve_combined(&options)?;
    let api_pool_max = config.api_pool_max()?;
    let worker_pool_max = config.worker_pool_max()?;
    let definitions = PROJECT_CRATE::named_graph_definitions();
    REMOTE_HTTP
    REMOTE_AI
    let attachment_config = RemoteAttachmentConfig::from_lookup(|name| config.get(name).map(|value| value.map(str::to_owned)))
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    if let Some(warning) = options.warning() { eprintln!("{warning}"); }
    let _logging = logging::init(concat!(env!("CARGO_PKG_NAME"), "-api-worker"))
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Logging))?;
    let attachments = AttachmentStore::remote_with_config(AttachmentRole::Api, &attachment_config).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    let _worker_attachments = AttachmentStore::remote_with_config(AttachmentRole::Worker, &attachment_config).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    let store = api_database.connect_store(api_pool_max).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Database))?;
    let worker_store = worker_database.connect_store(worker_pool_max).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Database))?;
    AI_COMBINED
    let worker = DistributedWorker::new(worker_store, &format!("worker-{}", std::process::id()), definitions, args.max_tasks, args.lease_ms)
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
    worker.advertise().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
    let control = Arc::new(DistributedControl::new(store));
    let reconciler = control.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(100));
        loop {
            interval.tick().await;
            if reconciler.reconcile_once().await.is_err() { eprintln!("claim reconciliation failed"); }
        }
    });
    let listener = tokio::net::TcpListener::bind(&args.bind).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Bind))?;
    let run = async move {
        loop {
            worker.run_once().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
            if worker.drain_if_requested().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))? { return Ok::<(), ExecutableError>(()); }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::select! {
        result = run => result?,
        result = axum::serve(listener, router_distributed_with_attachments(control, attachments)) => { result.map_err(|_| ExecutableError::operation(ExecutableOperation::Serve))?; }
    }
    Ok(())
}
"#;

const WORKER_SOURCE: &str = r#"use std::{env, time::Duration};
use blkit_core::{attachment_store::{AttachmentRole, AttachmentStore, RemoteAttachmentConfig}, distributed::DistributedWorker, logging::{self, tracing}, postgres_config::{DatabaseRole, EffectivePostgresConfig}, remote_executable::{ExecutableError, ExecutableOperation, RemoteArgs, RemoteExecutable}};

#[tokio::main]
async fn main() -> Result<(), ExecutableError> {
    let mode = RemoteExecutable::Worker;
    let Some(args) = RemoteArgs::parse(mode, env::args_os().skip(1))? else {
        println!("{}", mode.usage());
        return Ok(());
    };
    let config = EffectivePostgresConfig::from_env(args.env_file.as_deref())?;
    let options = config.connection_options()?;
    let database = config.resolve_role(DatabaseRole::Worker, &options)?;
    let pool_max = config.worker_pool_max()?;
    let definitions = PROJECT_CRATE::named_graph_definitions();
    REMOTE_HTTP
    REMOTE_AI
    let attachment_config = RemoteAttachmentConfig::from_lookup(|name| config.get(name).map(|value| value.map(str::to_owned)))
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    if let Some(warning) = options.warning() { eprintln!("{warning}"); }
    let _logging = logging::init(concat!(env!("CARGO_PKG_NAME"), "-worker"))
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Logging))?;
    let _attachments = AttachmentStore::remote_with_config(AttachmentRole::Worker, &attachment_config).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Attachments))?;
    let store = database.connect_store(pool_max).await
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Database))?;
    let id = format!("worker-{}", std::process::id());
    AI_SPLIT
    let worker = DistributedWorker::new(store, &id, definitions, args.max_tasks, args.lease_ms)
        .map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
    worker.advertise().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
    tracing::info!(worker_id = %id, "worker ready");
    loop {
        worker.run_once().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))?;
        if worker.drain_if_requested().await.map_err(|_| ExecutableError::operation(ExecutableOperation::Worker))? { return Ok(()); }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
"#;

const SERVER_SOURCE: &str = r#"use std::{env, path::Path, sync::Arc};
use blkit_core::{attachment_store::AttachmentStore, logging::{self, tracing}, runtime::{Engine, Registry, LocalStore}, server::router_with_attachments};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--help") {
        println!("usage: server [--env-file PATH] [DATABASE_FILE] [MAX_TASKS] [BIND_ADDRESS]\nDefault: blkit.db 32 127.0.0.1:3000");
        return Ok(());
    }
    let _logging = logging::init(concat!(env!("CARGO_PKG_NAME"), "-server"))
        .map_err(|e| { eprintln!("logging configuration: {e}"); e })?;
    if let Err(reason) = run(&args).await {
        tracing::error!(reason, "server error");
        return Err(reason.into());
    }
    Ok(())
}

async fn run(args: &[String]) -> Result<(), &'static str> {
    let mut env_file = None;
    let mut operands = Vec::new();
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--env-file" && env_file.is_none() {
            let path = iter.next().filter(|path| !path.is_empty() && !path.starts_with('-') && !path.contains("://")).ok_or("invalid --env-file PATH")?;
            env_file = Some(Path::new(path));
        } else if arg.starts_with("--") {
            return Err("invalid server option");
        } else {
            operands.push(arg);
        }
    }
    if operands.len() > 3 { return Err("usage: server [--env-file PATH] [DATABASE_FILE] [MAX_TASKS] [BIND_ADDRESS]"); }
    let database = operands.first().map_or("blkit.db", |s| s.as_str());
    let limit = operands.get(1).map_or(Ok(32), |value| value.parse::<usize>()).map_err(|_| "invalid MAX_TASKS")?;
    let bind = operands.get(2).map_or("127.0.0.1:3000", |s| s.as_str());
    let definitions = PROJECT_CRATE::named_graph_definitions();
    LOCAL_HTTP
    LOCAL_AI
    let attachments = AttachmentStore::local(Path::new(database), None).await.map_err(|error| { eprintln!("{error}"); "cannot initialize attachments" })?;
    let store = LocalStore::open(Path::new(database)).await.map_err(|_| "cannot open store")?;
    AI_LOCAL
    let registry = Registry::new(definitions).map_err(|_| "invalid process definitions")?;
    let engine = Arc::new(Engine::new(registry, store, limit).map_err(|_| "invalid server configuration")?);
    engine.recover().await.map_err(|_| "cannot recover instances")?;
    let listener = tokio::net::TcpListener::bind(bind).await.map_err(|_| "cannot bind server address")?;
    let address = listener.local_addr().map_err(|_| "cannot read bound address")?;
    tracing::info!(%address, "server listening");
    axum::serve(listener, router_with_attachments(engine, attachments)).await.map_err(|_| "server listener failed")?;
    Ok(())
}
"#;

const MOCK_AI: &str = "let definitions=blkit_core::inference::worker::offline(definitions,store.clone(),attachments.clone()).await?;";
const TEST_SOURCE: &str = concat!(
    include_str!("testing/protocol.rs"),
    include_str!("testing/runner.rs.in")
);

const MOCK_SOURCE: &str = r#"use std::{path::Path, sync::Arc};
use blkit_core::{
    attachment_store::AttachmentStore,
    outbound::{mock::Mock, with_mock},
    runtime::{Engine, Registry, LocalStore},
    server::router_with_attachments,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fixtures = std::fs::read_to_string("fixtures.json")?;
    let mock = Arc::new(Mock::new(&fixtures)?);
    let definitions = with_mock(PROJECT_CRATE::named_graph_definitions(), mock);
    let database = Path::new("mock.db");
    let attachments = AttachmentStore::local(database, Some(Path::new("attachments"))).await?;
    let store = LocalStore::open(database).await?;
    MOCK_AI
    let registry = Registry::new(definitions)?;
    let engine = Arc::new(Engine::new(registry, store, 32)?);
    engine.recover().await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    println!("Mock mode listening on http://{}", listener.local_addr()?);
    axum::serve(listener, router_with_attachments(engine, attachments)).await?;
    Ok(())
}
"#;

pub(crate) fn is_fixture(name: &str) -> bool {
    name.ends_with(".mock.bl") || name.ends_with(".test.bl")
}

pub(crate) fn discover(
    dir: &Path,
    sources: &mut Vec<PathBuf>,
    include: fn(&str) -> bool,
) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            discover(&entry.path(), sources, include)?;
        } else if kind.is_file() && name.ends_with(".bl") && include(&name) {
            sources.push(entry.path());
        }
    }
    Ok(())
}

#[test]
fn discovers_inference_reached_only_via_a_boundary() {
    let project = Project::load(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/boundary-events")
            .as_path(),
    )
    .unwrap();
    let programs = project.programs().unwrap();
    assert!(project.services(&programs).ai);
    let mut ordinary = programs;
    for process in ordinary.iter_mut().flat_map(|p| &mut p.processes) {
        if let Some(graph) = &mut process.source_graph {
            graph.flows = std::mem::take(&mut graph.flows)
                .into_iter()
                .enumerate()
                .filter_map(|(index, flow)| (!graph.events.contains_key(&index)).then_some(flow))
                .collect();
        }
    }
    assert!(!project.services(&ordinary).ai);
}
