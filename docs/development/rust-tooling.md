# Rust tooling

Use `fd` to locate paths, `rg` for text and `ast-grep` for Rust patterns.
Start with relevant symbols and use Serena for outlines, definitions and
references when available. Check macros, generated Rust strings and `.bl`
fixtures with `rg` as semantic references can miss them.

Use `rtk` only for optional previews. It can omit matches, hunks and
diagnostic details. Keep required verification commands unchanged.

## Nix development shell

Install Nix with the `nix-command` and `flakes` features enabled. From
the checkout root, enter the shell, fetch the locked dependencies for
offline generated builds and run the quick tests.

```sh
./dev
cargo fetch --locked --target host-tuple
just --list
just test-fast
```

Run `exit` to leave. For a single command use `./dev just lint` or
`./dev just test-local`. Start Codex from this shell so its MCP servers
can find `just`. The first use of OpenSpec and Serena downloads their
pinned versions through npm and uv respectively. No global install is
needed. The project supplies the C toolchain, Rust and Podman client.

| Environment | Configuration | Behaviour |
| --- | --- | --- |
| All | [flake.nix](../../flake.nix) | Rust 1.100.1, Python, just and a shared Cargo target |
| Linux x86-64 and ARM64 | [linux.nix](../../.config/nix/linux.nix) | GCC, binutils and rootless Podman socket detection |
| Windows via WSL 2 | [wsl.sh](../../.config/nix/wsl.sh) | Linux shell with a warning for targets on Windows drives |
| Apple Silicon | [macos.nix](../../.config/nix/macos.nix) | Clang and Apple SDK |

On Windows, install Nix inside the WSL distribution. Clone into its Linux
filesystem and run the commands there. Native Windows and Intel Macs have
no shell. Storage inventory and artifact retirement require Linux.

The [launcher](../../dev) runs `nix develop` on standard installations.
On rootless Linux it resolves home directory symlinks such as Fedora
Atomic's `/home`, then loads `nix print-dev-env` inside the private store
mount. This makes Bash available during startup. Development binaries
use the loader and libraries in your local Nix store, so keep that store
available when running them outside the shell. Build deployment artifacts
in the target environment.

### Choosing a shell

- `./dev` includes the [developer tools](../../.config/nix/developer.nix).
- `./dev --shell ci` supplies just the Rust build and test tools for Linux
  and macOS. Use this for a smaller checkout environment.
- `./dev --shell files` supplies the pull request file checks on x86-64 Linux.
- `./dev --shell miri` supplies the nightly interpreter on demand.

`flake.lock` pins Nixpkgs and the Rust overlay. Evaluate every platform with
`nix flake check --all-systems --no-build` and run checks on the actual
systems before claiming runtime support. The default Cargo target is the
primary checkout's `target/` across Git worktrees. An explicit
`CARGO_TARGET_DIR` takes precedence.

### Container tests

Testcontainers uses the Docker-compatible API exposed by Podman or Docker.
Two PostgreSQL tests also use a CLI for interactive `exec` and archive
`cp`. They prefer Podman for Podman sockets and Docker for other endpoints
when both clients are installed. Set `BLKIT_TEST_CONTAINER_CLI=podman` or
`BLKIT_TEST_CONTAINER_CLI=docker` to choose explicitly. For a custom endpoint,
set `DOCKER_HOST` to the service that owns the containers. The tests pass
this endpoint to Podman as `CONTAINER_HOST` for the child process only.
Run `scripts/test-container.sh version` to check the selected client and server.

#### Linux and WSL 2

The Nix shell detects an existing rootless Podman socket in
`$XDG_RUNTIME_DIR/podman/podman.sock` when neither `DOCKER_HOST` nor
`DOCKER_CONTEXT` is set. On a systemd host with Podman installed, you
can start the user socket and select it in the current shell with

```sh
systemctl --user start podman.socket
export DOCKER_HOST="unix://$XDG_RUNTIME_DIR/podman/podman.sock"
scripts/test-container.sh version
```

For Docker Desktop with WSL integration, use its Docker socket and CLI.
Set `DOCKER_HOST` before entering the shell if a Podman socket is also active.

#### macOS

On macOS, Podman runs Linux containers in a VM. Entering the shell
leaves the VM and your current container connection alone. The local
test suite can run without a VM.

To use Podman, check `podman machine list` inside the shell. Create the
default VM once with `podman machine init` if it does not exist. Start it
with `podman machine start` when stopped. In each shell where you want to
use that VM, point Testcontainers and Podman at the same socket.

```sh
format='{{.ConnectionInfo.PodmanSocket.Path}}'
socket=$(podman machine inspect --format "$format") &&
  test -S "$socket" &&
  export DOCKER_HOST="unix://$socket" BLKIT_TEST_CONTAINER_CLI=podman &&
  scripts/test-container.sh version
```

Check that the server is Podman before running the full suite. You can stop
the VM with `podman machine stop` when finished.

## Optional CodeGraph trial

Start in the worktree you intend to inspect. The development shell pins CodeGraph
and disables telemetry and update checks. Initialise once per worktree.
The index stays in the self-ignored `.codegraph/` directory. The launcher
checks for a local index so a new feature worktree under `.worktree/`
cannot silently use the primary checkout's index.

```sh
just codegraph init --yes --local-only
just codegraph status
codex -c mcp_servers.codegraph.enabled=true
```

The project MCP entry is opt-in for each Codex session. It exposes
exploration, caller, callee, impact and status queries. Check the reported
project path before following references. The server watches files while
connected. After switching revisions or working offline, run
`just codegraph sync` before relying on CLI results.

Start with a symbol name when you have one. A broad exploration can
return thousands of characters of source. Limit the file count or use
`callers` when you only need references. These CLI examples also work
outside an MCP session.

```sh
# Before proposing a change, compare the two reply consumers.
just codegraph explore --max-files 2 consume_response
# Before editing, find callers that a change could affect.
just codegraph impact accept_response_with_attachments
# During independent review, trace both local and PostgreSQL consumers.
just codegraph callers consume_response
```

Confirm important edges in source with Serena or `rg`. Use `rg` for `.bl`
files, macros and generated Rust templates. A missing graph edge cannot
establish that a caller is absent. Keep each reviewer's notes private
until adjudication.

For the next retro, record the question, tool used, navigation calls,
elapsed investigation time, context size and any missed callers or review
findings in the delivery record. Label character counts separately when
token counts are unavailable. Compare similar questions using the existing
tools and record index setup separately. This trial is optional.

## Rust checks

- `just lint` runs the same Rust lint checks as pull request CI.
  It checks formatting, then runs Clippy with warnings denied for the CLI
  in isolation and for the workspace with all targets and features enabled.
  The equivalent script is `sh scripts/check-rust.sh`.
- `just lint-features` checks minimal core and the local runtime
  separately. Use it for changes to Cargo features or conditional code.
  A workspace build combines features and can hide configuration errors.
- `just lint-docs` builds workspace documentation and rejects broken
  intra-doc links. Use it for Rust documentation or public API changes.

The workspace opts into Clippy checks for debug macros, fallible `From`
implementations, large futures and undocumented unsafe blocks. The dev
harness allows generated fixture names, unused helpers and expression
parentheses inside its generated modules. Keep those exceptions local.

## Delivery tests

- Run heavyweight Cargo commands one at a time against the shared target.
  This includes generated consumers, rustdoc, Clippy and workspace tests.
  Leave each command's internal scheduling intact.
- Start with a failing case. For compiler changes, cover all three levels
  where applicable. Check that invalid source produces a diagnostic before
  Rust emission, compile a valid generated consumer, then execute it and
  assert the business result. Exercise literals as well as variables,
  shadowing and alternative paths when they affect the change.
- For changes spanning the compiler and runtime, compile one representative
  generated scope and one handwritten graph early, before porting all
  fixtures. Use `just test-fast` for source checks and
  `just test-generated <name>` for a selected generated consumer.
  When a batch fails, inspect its first Rust diagnostic and isolate the
  relevant consumer before counting independent defects.
- For each new persisted field, exercise a valid round trip and a valid
  value in the wrong location, such as another activation or branch.
  Verify recovery rejects incompatible data before dispatch and preserves
  committed progress. Include restart and handoff when both are affected.

### Property tests

Proptest runs as a development dependency in the transpiler and core.
`just test-fast` checks exact scientific notation and rejects excess
mantissa precision. The local workspace suite also varies batch inputs,
completion order and checkpoint position across sequential and parallel
execution. It checks that restoration preserves output order and skips
committed items.

Use `PROPTEST_CASES=1024 just test-fast` for a deeper compiler check.
When a property fails, save the minimal example and the reported seed.
Keep relevant regression seeds alongside the tests and add a focused
example when it clarifies the invariant.

### Stress tests

For changes to scheduling, cancellation or worker ownership, repeat the
affected test before long verification runs. Use the exact Rust name,
including any module path. The optional second argument is a positive
count and defaults to 12.

```sh
just test-stress cancelling_async_task_drops_its_pending_future 3
# Requires the container services used by the full suite.
just test-stress distributed_takeover_keeps_prior_cycle_activation_committed
```

Nextest runs matching workspace tests serially with retries disabled.
An empty selection fails. Record the test name, repetition count and any
failing iteration. The full single-threaded Cargo suite remains required.

### Build timings

The build wrapper requests Cargo timing reports for top-level `test` and
`nextest run` commands. Use the timestamped HTML file in
`$CARGO_TARGET_DIR/cargo-timings/` (normally `target/cargo-timings/`).
The latest-report alias can change on the next build. Nested fixture
builds are excluded. Track compilation time separately from test execution
and compare runs with similar caches, profiles and job counts.

### Nix storage

The Nix store is shared by projects and worktrees. The x86-64 Linux
development shell at the migration revision referenced 4.07 GiB of
packages. The CI shell referenced 2.31 GiB. These totals overlap. Use
`./dev --shell ci` for Rust-only work to avoid fetching agent and analysis
tools. Miri and the file-check environment are separate downloads.

To compare package sets on Linux, run this from the checkout root outside
the shell. Substitute your Nix system on another architecture.

```sh
nix build --no-link .#devShells.x86_64-linux.default .#devShells.x86_64-linux.ci
nix path-info -Sh .#devShells.x86_64-linux.default .#devShells.x86_64-linux.ci
```

The closure sizes above describe the referenced packages. Use
`du -sh /nix/store` to measure the actual store, including old versions,
other projects and build dependencies. For rootless Nix, run this inside
the shell. Count the Cargo target separately. The npm, uv and Cargo
download caches and container storage are separate from both figures.

### Shared target usage

Run `just storage-report` from the primary Linux checkout before a
delivery, before full verification and after a budget stop. It shows the
allocated size of `target/`, remaining headroom, retained outputs and
estimated savings. While a guarded build is active, only the size and
headroom are available. Use `just storage-report --details` when
idle to inspect package hashes, profiles, features and last observations.
Hard links count once in the total. Several checks can use the same files,
so their rows overlap.

The Cargo wrapper tracks the primary target, including runs from feature
worktrees that share it. On Linux it watches Cargo fingerprint reads and
writes, including cache hits, and records newly created units. It keeps
the last two successful sets per operation, recent observations and
sampled peak growth under `target/.blkit-storage/`. No command arguments
or environment values go into the history. The preflight compares past
growth with available space. A warm build can underestimate the space a
changed dependency will need. The [disk limits](../reference.md#build-storage)
still apply throughout each build.

Nested builds register uniquely named temporary packages before compilation.
If a run is interrupted, the next guarded build checks for abandoned
registrations before enforcing the budget. Recovery uses offline Cargo
cleanup for the registered dev packages only, with the original manifest,
an exited owner and an idle target. It preserves logs and scratch files.
Normal fixture release can also finish above the build cap.

### Delivery cleanup

After publication and worktree removal, run these commands in the primary
Linux checkout with the shared `target/` idle. Use the absolute path to the
[passing workspace log](openspec-delivery.md#integrate-and-publish).
Review the file list and reasons before applying. Save the output alongside
the delivery evidence.

```sh
just clean-delivery --test-log "$full_log"
just clean-delivery --test-log "$full_log" --apply
```

By default the command previews BLKit libraries and Rust metadata whose
compiler records point to a missing, unregistered `.worktree/` checkout.
The log adds integration-test executables over 24 hours old when a newer
executable for the same package and test passed. The log must end with
`cargo-test-exit=0`. Omit `--test-log` if another worktree is registered or
the log is unavailable. Defer cleanup while builds or tests are running.
Both log-based modes preserve the last two successful sets per operation
and all units observed within the last seven days.

Next, check the broader inventory. Save the preview, review each path
and replacement and apply only when the target is idle and the plan is
still appropriate. A deferred plan lists the missing evidence. Let normal
development fill gaps in the history.

```sh
just storage-report
just storage-clean
just storage-clean --apply
just storage-report
```

`storage-clean` requires the primary checkout to be the only registered
worktree. The exact, unfiltered commands for `test-fast`, `test-local`,
`test-generated`, `lint` (workspace Clippy), `check-features`, `lint-docs`
and the serial full workspace test must have passed within seven days
with the current workspace manifests and lockfile. Incomplete monitoring
blocks retirement. A failed check cannot certify a replacement.

The planner protects both successful sets for each operation and all
observations from the last seven days, including failed attempts. An
unobserved file over 24 hours old still needs positive evidence. The tool
checks rustc dep-info, Cargo fingerprints, source location, ownership,
file format and a verified replacement for the same crate, target and
output type. It recognises BLKit outputs and crates.io library builds.
Compiler, flags, profile and configuration must match. For a version still
in the lockfile it also checks features and source identity, allowing
the BLKit feature additions described below. A removed dependency version
needs a verified version from the current lockfile. Cargo can rebuild
retired outputs if a different dependency combination needs them again.
The tool preserves linked files, unknown outputs, source caches, build
scripts, release builds, logs and container storage.

### Recovering space between deliveries

A budget stop can occur while several feature worktrees share a target.
Stop builds in **all** of them. From the primary checkout, use the last
successful full workspace log for an explicit, tests-only preview.

```sh
just clean-delivery --superseded-tests --test-log "$full_log"
```

If that log has no matching replacements, run whole test targets that
already built in the current workspace, provided the runner has headroom.
For example, capture a separate log for
`python3 tools/cargo-test.py test --locked --workspace --lib --test engine -- --test-threads=1`.
Record the command and its actual exit status using the same log format.
Only use this targeted log with `--superseded-tests`. Each binary must pass
its entire test set. Full verification still requires the serial workspace
run before publication.

Check the paths and replacement names before repeating the command with
`--apply`. Keep the preview and result in the delivery record. This mode
allows recent binaries and registered worktrees. It requires a newer
unfiltered pass for the same package and integration or library test, with
the tested executable still present and unchanged since the log. Require
matching compiler, target, profile, flags and configuration. Dependencies
and dep-info can differ. Feature lists must match unless the package has
added features. In that case every registered worktree must declare the
new set and the replacement must enable all previously active features.
Keep variants still selectable from the same manifest. A worktree that
needs an older dependency combination can rebuild it.
Skip this step if another process relies on a specific cached test binary.

Cargo can retain several builds of the same library when generated roles
or test configurations select different features on a transitive dependency.
For example, the Turso SDK crates in the pinned version each produce a Rust
library, a static archive and a shared library per build. Their aggregate
size in a shared target reflects multiple dependency selections. Use
`du -sh target/debug/build/turso*` to check the contribution locally.
Only the separate `storage-clean` command can retire superseded dependency
outputs.

The `clean-delivery` command recognises the Linux debug output layout
of the pinned toolchain.
It leaves dependencies, linked files, unknown outputs, logs and failed
test scratch directories in place. If the command cannot establish
ownership or obtain the locks, record what it skipped and why. Never
clear the shared target or container storage to meet a budget.

## Targeted analysis

Run these checks on demand from the development shell.
They run separately from the standard lint pass.

- **Dependencies** — After manifest or lockfile changes, run `just audit`
  for RustSec advisories, bans and sources across the locked workspace.
  Check network access if the advisory database cannot refresh. Review each
  match against the versions and features in use. `just licenses` lists
  dependencies by licence for review. The project has no licence allowlist.
- **Features** — For changes to core features or optional dependencies, run
  `just check-features`. It compiles each feature individually, as well
  as minimal and all-feature builds. Keep `lint-features` for strict Clippy
  on representative combinations.
- **Coverage** — Use `just coverage blkit-transpiler` to identify gaps
  in one package's library unit tests. This excludes integration and
  generated-consumer tests.
- **Miri** — From outside the default shell, enter `./dev --shell miri` for
  the pinned nightly. Run `just miri-setup` once to prepare its sysroot.
  For unsafe code or suspected undefined behaviour,
  select a small, isolated library test with
  `just miri blkit-transpiler failed_alternative_does_not_discard_valid_branch`.
  Check that the filter matched a test.
- **Mutation testing** — Use `just mutants <file> [pattern]` on a
  library source file. Pass a repository-relative path and an optional
  regular expression to narrow the mutations. One worker tests a scratch
  copy with the package's library tests by default. Review survivors in
  `mutants.out/` and rerun with a relevant integration target before adding
  assertions. For example, this checks the compiler's identifier helper.

  ```sh
  just mutants --test language crates/blkit-transpiler/src/compiler.rs \
    'replace identifier -> bool with false$'
  ```

## Dependencies and APIs

- Filter `cargo tree` or `cargo metadata --format-version 1` to the packages
  and features in question.
- For unfamiliar public APIs, use the standalone CLI
  `rust-docs-mcp call get_item --params` with JSON specifying the crate,
  version from `Cargo.lock` and item path.
- For public API changes, run
  `cargo semver-checks -p blkit-core --baseline-rev <base> --default-features`.
  Replace `<base>` with the comparison revision and include affected features
  with `--features`.
- Treat `cargo machete --json --skip-target-dir` as advisory. Check stderr,
  crate aliases, generated code and shared test helpers before removing
  dependencies.
