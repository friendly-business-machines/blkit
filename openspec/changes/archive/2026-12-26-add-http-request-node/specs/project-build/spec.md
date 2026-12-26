# Project build

## MODIFIED Requirements

### Requirement: Projects discover sources and select one build target
A blkit project SHALL discover application `.bl` files under the project root without a source list in its manifest. Files ending in `.mock.bl` or `.test.bl` SHALL be development fixtures, excluded from application source discovery, validation, generated artifacts and deployment packages. Ordinary `.bl` files under `tests/` remain application sources. The project SHALL require exactly one `build_target` value from `crate`, `api-only`, `api-worker`, `api-worker-split`, `worker-only`, or the compatibility values `server` and `worker`. `api-worker` SHALL additionally require `persistence = "local"` or `persistence = "remote"` in `blkit.toml`; the other new targets SHALL select their single supported backend without an extra persistence field. The `server` and `worker` values SHALL remain equivalent to local `api-worker` and remote `worker-only`, respectively, without requiring a new field. `blkit transpile [PROJECT_DIR]` SHALL generate a Cargo project in `PROJECT_DIR/.blkit` for the selected target, defaulting `PROJECT_DIR` to the current directory, without invoking `cargo build` or claiming a compiled artifact. `crate` SHALL generate a reusable Rust library. `api-only` SHALL generate only a PostgreSQL-backed HTTP binary, shall succeed without `.bl` sources, and SHALL admit identities advertised by live workers rather than linking executable process definitions. `api-worker` SHALL generate one executable serving HTTP and running a worker using either a local durable store or PostgreSQL as selected. `api-worker-split` SHALL generate independently buildable remote API and worker binaries; `worker-only` SHALL generate a remote worker binary. Any discovered `.bl` source SHALL still validate, but targets with a worker SHALL require at least one source and SHALL derive compiled definitions from all valid discovered sources. Users SHALL NOT need to author the generated Cargo project, but SHALL invoke Cargo themselves to compile it. `blkit build` SHALL NOT remain an alias for project transpilation.

#### Scenario: Reusable crate
- **WHEN** a project with valid `.bl` sources selects `crate` and the user invokes `blkit transpile`
- **THEN** `.blkit` contains a Cargo manifest and library source exposing the process definitions, and the CLI does not compile the library

#### Scenario: Worker target
- **WHEN** a project selects the legacy `worker` or new `worker-only` target and invokes `blkit transpile`
- **THEN** `.blkit` contains a Cargo manifest and worker source using the project's process definitions, which the user can compile with Cargo into a remote worker that claims only matching process identities from PostgreSQL and requires a separate distributed API for REST access

#### Scenario: All-in-one server target
- **WHEN** a project selects the legacy `server` target or `api-worker` with local persistence and invokes `blkit transpile`
- **THEN** `.blkit` contains a Cargo manifest and source for one local HTTP executable whose in-process worker polls persisted work and executes compiled definitions with a concurrency limit, without PostgreSQL or a separate worker process

#### Scenario: One remote executable
- **WHEN** a project selects `api-worker` with remote persistence and invokes `blkit transpile`
- **THEN** `.blkit` contains a project buildable into one PostgreSQL-backed executable that serves the API and runs an advertised worker with the project's compiled definitions

#### Scenario: Separate remote executables
- **WHEN** a project selects `api-worker-split` and invokes `blkit transpile`
- **THEN** `.blkit` contains independently buildable API and worker binaries; only the worker binary links the project's compiled process definitions

#### Scenario: Source-free remote API
- **WHEN** a project with no `.bl` sources selects `api-only` and invokes `blkit transpile`
- **THEN** `.blkit` contains a buildable PostgreSQL-backed HTTP binary with no compiled process definitions, able to admit requests for any identity advertised by a live matching worker in its PostgreSQL store

#### Scenario: User builds locally or elsewhere
- **WHEN** transpilation succeeds for any target
- **THEN** the user can invoke Cargo with the generated project manifest locally or on another machine with its required inputs, and blkit has not run `cargo build`

#### Scenario: Old project command
- **WHEN** the user invokes `blkit build`
- **THEN** the CLI rejects the removed command rather than compiling a binary or silently transpiling

#### Scenario: Exactly one target
- **WHEN** `build_target` is absent, names an unsupported target, or specifies multiple targets
- **THEN** transpilation fails with an actionable diagnostic rather than reporting a successful generated project

#### Scenario: Discover every source
- **WHEN** a project contains two application `.bl` files in different directories and declares no source paths
- **THEN** transpilation discovers and validates both, and generates the selected Cargo project with all compiled process definitions in each executable that needs them

#### Scenario: No sources or invalid source
- **WHEN** a target other than `api-only` has no discoverable application `.bl` file, or any discovered source in any target is invalid
- **THEN** transpilation fails with an actionable diagnostic and does not report a successful generated project

#### Scenario: Production isolation
- **WHEN** a project contains normal sources and an invalid test case or mock carrying a unique sentinel
- **THEN** production transpilation succeeds as it would without the fixtures, no fixture appears in generated code, manifests or binaries, and direct compilation of a fixture as application source fails

#### Scenario: Fixtures alone
- **WHEN** only mock or test files exist in a worker project
- **THEN** the worker still fails the application source requirement

#### Scenario: Isolated development output
- **WHEN** a developer runs the local mock command against a project configured for remote deployment
- **THEN** it builds a separate local runner without changing the selected target, generated production files, application lockfiles or live databases

### Requirement: Generated projects link only the runtime crate required for their target
Project transpilation SHALL emit Rust that imports `blkit_core` and manifests that depend on `blkit-core`, not `blkit-transpiler`. The generated project SHALL select only dependencies and runtime capabilities needed by each independently built output. Core SHALL offer additive `api-server` (HTTP), `worker` (execution with either storage backend), `local-persistence`, and `remote-persistence` capabilities; enabling both persistence capabilities SHALL remain supported. A `crate` build SHALL NOT include compiler/CLI, local-store, HTTP, PostgreSQL, or operational logging stacks in its normal dependency graph. `api-only` SHALL select `api-server` with `remote-persistence`, without generated process definitions or worker-execution dependencies. `worker-only` SHALL select `worker` with `remote-persistence`, without HTTP-server or local-store dependencies. Local and remote `api-worker` SHALL select `api-server` with `worker` and their corresponding persistence capability, excluding the unused backend; `api-worker-split` SHALL build its API and worker independently with their respective role features and `remote-persistence`. A production executable with a worker role and a compiled HTTP request SHALL enable the outbound client. Other targets SHALL NOT enable this capability. Selected targets SHALL retain existing process behavior and Rust consumer interfaces except for the documented local queuing, import, and distributed-API-admission changes.

#### Scenario: Small reusable crate
- **WHEN** a valid project selects `build_target = "crate"` and runs `blkit transpile`
- **THEN** its generated Cargo project builds with `blkit-core` and none of the compiler/CLI, local-store, HTTP, PostgreSQL, or logging dependencies in its normal dependency graph

#### Scenario: Worker dependencies
- **WHEN** a valid project selects `build_target = "worker-only"` and runs `blkit transpile`
- **THEN** the resulting worker builds and executes using remote persistence and worker execution without pulling in local-store or HTTP-server dependencies

#### Scenario: Local server dependencies
- **WHEN** a valid project selects `build_target = "api-worker"` with local persistence and runs `blkit transpile`
- **THEN** the resulting single binary builds HTTP and local queued worker execution without pulling in PostgreSQL dependencies

#### Scenario: API-only dependencies
- **WHEN** a project selects `api-only` and builds the generated API project
- **THEN** that build excludes compiler, local-store, worker-execution dependencies, and compiled process definitions

#### Scenario: Split API dependencies
- **WHEN** a valid project selects `api-worker-split` and builds only the generated API package
- **THEN** that build excludes compiler, local-store, and worker-execution dependencies and does not link compiled process definitions, while the separately built worker excludes HTTP-server dependencies

#### Scenario: Combined role dependencies
- **WHEN** a valid project selects `api-worker` with remote persistence and builds its executable
- **THEN** it contains HTTP and worker execution with remote persistence in one binary

#### Scenario: Additive persistence features
- **WHEN** a Rust consumer enables both `local-persistence` and `remote-persistence` in `blkit-core`
- **THEN** the feature combination compiles rather than being rejected as mutually exclusive

#### Scenario: A split deployment calls a carrier
- **WHEN** the worker includes a process using an HTTP peer
- **THEN** its independently built executable has the outbound client and no API server, and the API package neither links that capability nor requires the credential

#### Scenario: Select only the needed capability
- **WHEN** local combined, remote combined and worker-only projects are generated with and without HTTP declarations
- **THEN** the outbound capability is enabled only where compiled processes use it, including in child processes

#### Scenario: Library and direct Rust consumers
- **WHEN** a graph containing an HTTP node is built as a crate or emitted from a single file
- **THEN** its typed definitions compile without a bundled client, an executor with the outbound capability can run it, and execution without that support reports an explicit error before sending
