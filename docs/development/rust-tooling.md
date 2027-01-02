# Rust tooling

Use `fd` to locate paths, `rg` for text and `ast-grep` for Rust patterns.
Start with relevant symbols and use Serena for outlines, definitions and
references when available. Check macros, generated Rust strings and `.bl`
fixtures with `rg` as semantic references can miss them.

Use `rtk` only for optional previews. It can omit matches, hunks and
diagnostic details. Keep required verification commands unchanged.

## Nix development shell

From the checkout root, run [setup](../../setup-dev-env.sh) once. Then
use `nix develop` whenever you want to work in the pinned environment.

```sh
./setup-dev-env.sh
nix develop
just --list
just test-fast
```

`./setup-dev-env.sh` reuses an existing Nix installation. If Nix is missing, it
asks before running the [official installer](https://nixos.org/download/).
On Fedora Atomic it offers `rpm-ostree install nix-core` instead. Reboot
into the new deployment and rerun `./setup-dev-env.sh` after installation.
Run setup in the environment where you plan to use Nix. A Toolbx
container has its own executables even when it shares your home directory.

If needed, setup appends `extra-experimental-features = nix-command flakes`
to your Nix user configuration (normally `~/.config/nix/nix.conf`).
On rootless Linux, Nix rejects symlinks in the store path. If the
automatic store path crosses a symlink such as Fedora Atomic's `/home`,
setup saves its physical path as `store` in the same file. This lets
you run `nix develop` without changing `HOME`. Setup preserves explicit
store choices. These settings apply across projects.

Setup caches the locked Cargo dependencies for offline generated builds
and runs `pre-commit install --install-hooks` to install the Git hook and
prepare the TruffleHog secret scan. Commit from the development shell
so Git can find the pinned tools. On rootless Linux, the hook interpreter
is only available inside Nix. Rerun setup after dependency updates.
Open a new terminal if the installer changed your `PATH`.

Inside the shell, run `just lint` or `just test-local` directly. Use `exit`
to leave. For one command from outside the shell, run

```sh
nix develop --no-update-lock-file -c just lint
```

Setup, CI and the Codex launcher use `--no-update-lock-file` to fail if
`flake.nix` requires a change to `flake.lock`. This flag applies to one
Nix invocation. Repeat it on separate Nix commands that evaluate the
flake if you want the same check. Plain `nix develop` reuses the pinned
revisions but can update a stale lockfile.

The first use of OpenSpec and Serena downloads their pinned versions
through npm and uv respectively. No global install is needed. The project
supplies the C toolchain, Rust and Podman client.

| Environment | Configuration | Behaviour |
| --- | --- | --- |
| All | [flake.nix](../../flake.nix) | Rust 1.100.1, Python, just and a shared Cargo target |
| Linux x86-64 and ARM64 | [linux.nix](../../.config/nix/linux.nix) | GCC, binutils and rootless Podman socket detection |
| Windows via WSL 2 | [wsl.sh](../../.config/nix/wsl.sh) | Linux shell with a warning for targets on Windows drives |
| Apple Silicon | [macos.nix](../../.config/nix/macos.nix) | Clang, Apple SDK and Podman socket detection |

On Windows, clone into the WSL distribution's Linux filesystem and run
`./setup-dev-env.sh` and `nix develop` there. Native Windows and Intel Macs have
no shell. Storage inventory and artifact retirement work on Linux,
including WSL 2, and Apple Silicon macOS.

Development binaries use the loader and libraries in your local Nix store.
Keep that store available when running them outside the shell. Build
deployment artifacts in the target environment.

### Choosing a shell

- `nix develop` includes the [developer tools](../../.config/nix/developer.nix).
- `nix develop .#ci` supplies just the Rust build and test tools for Linux
  and macOS. Use this for a smaller checkout environment.
- `nix develop .#files` supplies the pull request file checks on x86-64 Linux.
- `nix develop .#miri` supplies the nightly interpreter on demand.

`flake.lock` pins Nixpkgs and the Rust overlay. Run `just check-flake`
before review and on the clean rebased branch before full verification.
It runs `nix flake check --no-update-lock-file --all-systems --no-build`.
It fails if the flake requires a lockfile change or a shell fails to
evaluate. A matching local edit to `flake.lock` can pass, so the clean
checkout matters. Run checks on the actual systems before claiming
runtime support.

The default Cargo target is the primary checkout's `target/` across
Git worktrees.
An explicit `CARGO_TARGET_DIR` takes precedence.

### Running Codex

Run [`./launch-codex.sh`](../../launch-codex.sh) from the checkout root
in a host terminal, outside any Nix shell. The launcher runs the pinned CLI
inside `nix develop --no-update-lock-file` and creates a Git-ignored
`.codex/home/` in the primary checkout. All linked worktrees share that
Codex home and its daemon. Credentials, settings
and session history are separate from your usual Codex home and can be
lost if you delete the checkout or clean ignored files.

With no arguments, the launcher checks `codex login status`. If you are
signed out, it runs `codex login` before opening the interactive session
so the daemon can start on first use. Use `/rc` to enable remote control
and pair a device.

Explicit arguments go straight to Codex without the login check.
Use `./launch-codex.sh resume` to resume a session or
`./launch-codex.sh --no-daemon` to run without the background server.

### Sync BLKit chats with Rex

Keep Rex running on the Mac mini and connect Android to the same BLKit
Codex server. In the BLKit Codex CLI, use `/hooks` to review and trust
both commands that run [scripts/rex-codex.py](../../scripts/rex-codex.py)
in [.codex/hooks.json](../../.codex/hooks.json).

- **Sync BLKit chats with Rex** runs on `UserPromptSubmit`.
- **Check for an archived Rex chat** runs on `SessionEnd`.

Review them again after a command or timeout changes. Disable both
in `/hooks` to opt out.

Each message on either device triggers a one-time comparison of saved
BLKit user chats with Codex panes across local Rex sessions. The script
uses chat IDs and archive status. It ignores the message text. It opens
missing chats in the `blkit` session, creating that session if needed,
and closes panes for archived chats. It never starts the Rex server.
New tabs are named `Codex · <last eight characters of the thread ID>`.
They run `./launch-codex.sh resume <thread ID>` from the original worktree
when available.

You can also start a chat yourself in a Rex shell with `./launch-codex.sh`.
BLKit's project settings append the thread ID to the Codex terminal title.
Rex checks that the foreground Codex process owns the title and that its
shortened ID matches exactly one saved thread. Keep `thread-id` last if
you customise the title. Command-line `-c tui.terminal_title=...` overrides
prevent Codex 0.180 from connecting to the shared daemon automatically.

Codex runs `SessionEnd` before it records an archive. The hook starts a
short-lived check and returns so Codex can finish. The check looks for
the archive over the next three seconds and exits within seven seconds
including Rex calls. Both the database and the archived transcript must
confirm the archive. The check verifies the displayed chat again just
before closing its pane. This closes the shell underneath Codex too.
The tab disappears when its last pane closes. Other panes in a split
tab stay open, as does a shell you've already returned to. No watcher
or login item is installed.

Closing a Rex tab leaves the chat active. To remove a chat from both
lists, archive it in Codex. Restored chats, closed tabs, archives of
unloaded chats and changes made while Rex was offline catch up on
the next message. To sync sooner, run `python3 scripts/rex-codex.py --sync`
from the primary checkout. The script never archives or deletes chats.

If the first message arrives before the chat has been saved, the script
retries for up to thirteen seconds. On failure, check
`.codex/home/rex-codex.log` for the thread ID and failed step. Run
`python3 scripts/test-rex-codex.py` to test with a simulated Rex.

### Codex daemon settings

The launcher enables daemon startup and disables automatic daemon updates
when creating the settings files. After a Nix environment change, finish
active work and run `./launch-codex.sh app-server daemon restart` to pick
up the new environment. If the pinned CLI version changes, use
`./launch-codex.sh app-server daemon update --from-cli` to refresh the
daemon package.

On rootless Linux without a host `/nix/store`, install Bubblewrap
(`bwrap`). Nix would otherwise use `chroot`, where Linux prevents Codex
from creating its sandbox. The launcher mounts the existing store
read-only at `/nix/store` in a private namespace before Nix starts.
The mount lasts while processes in that namespace are running. Codex
still applies its own sandbox.

### Container tests

Testcontainers uses the Docker-compatible API exposed by Podman or Docker.
The test runner also uses the CLI for inventory and cleanup. Two PostgreSQL
tests use it for interactive `exec` and archive `cp`. The wrapper prefers
Podman for Podman sockets and Docker for other endpoints
when both clients are installed. Set `BLKIT_TEST_CONTAINER_CLI=podman` or
`BLKIT_TEST_CONTAINER_CLI=docker` to choose explicitly. For a custom endpoint,
set `DOCKER_HOST` to the service that owns the containers. The tests pass
this endpoint to Podman as `CONTAINER_HOST` for the child process only.
Run `scripts/test-container.sh version` to check the selected client and server.

Use `blkit_test_containers` for every new database or object store fixture.
The engine reserves two names per service across worktrees. The paired
restore rehearsal needs both PostgreSQL instances and both SeaweedFS
instances at once. Run the suite serially with `just test-full`. A test
waits up to three minutes for a busy slot. Leave
`TESTCONTAINERS_COMMAND=keep` unset.

Only the PostgreSQL port (5432) and SeaweedFS S3 port (8333) are published,
each on a random IPv4 host port. The default is loopback. Devcontainers
using `host.docker.internal` or `host.containers.internal` publish on all
IPv4 interfaces so the bridge can reach the host. Set `BLKIT_TEST_BIND_IP`
to a reachable host IPv4 address to restrict that binding.

```sh
just container-report
just container-clean          # preview
just container-clean --apply  # remove verified abandoned fixtures
```

The full runner checks for abandoned fixtures before starting. After
success, failure or interruption, it verifies cleanup for its own run.
Container-free suites can run without an engine. Direct Cargo tests
still use automatic removal on drop. After a hard kill, run the full
runner or the cleanup command with the same target and engine.

Cleanup checks the service, pinned image, reserved name, Testcontainers
label and BLKit labels against a local record in
`$CARGO_TARGET_DIR/.blkit-containers` (by default under `target/`).
Each test process locks its record until it exits. Only an unlocked
record authorises removal by full container ID, including anonymous
volumes. A PID or age alone cannot establish ownership. Containers with
missing records or older, unlabelled fixtures need manual investigation.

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

On macOS, the pinned Podman client uses the native per-user temporary
directory so the VM socket stays accessible across Nix shells. When the
default VM is already running, the shell sets `DOCKER_HOST` for Testcontainers
unless you selected a Docker context, another engine or a Podman connection.
Entering a shell never creates or starts a VM.

Check `podman machine list` inside the shell. Run `podman machine init`
once if the default VM does not exist, then `podman machine start` if
stopped. Enter a new shell or connect the current one with these commands.

```sh
format='{{.ConnectionInfo.PodmanSocket.Path}}'
socket=$(podman machine inspect --format "$format") &&
  test -S "$socket" &&
  export DOCKER_HOST="unix://$socket" BLKIT_TEST_CONTAINER_CLI=podman &&
  scripts/test-container.sh version
```

Check that both client and server report Podman before the full suite.
You can stop the VM with `podman machine stop` when finished.

## Optional CodeGraph trial

Start in the worktree you intend to inspect. The development shell pins
CodeGraph and disables telemetry and update checks. Initialise once per
worktree inside `nix develop`.
The index stays in the self-ignored `.codegraph/` directory. The launcher
checks for a local index so a new feature worktree under `.worktree/`
cannot silently use the primary checkout's index.

```sh
just codegraph init --yes --local-only
just codegraph status
```

Then exit the shell and run from the same worktree in the host terminal.

```sh
./launch-codex.sh -c mcp_servers.codegraph.enabled=true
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

### Test executables

The workspace test profile strips symbols from BLKit executables. Assertions
and overflow checks stay enabled. Registry dependencies keep the dev profile's
stripping setting so nested builds can reuse them. For backtraces with
function names, run `CARGO_PROFILE_TEST_STRIP=debuginfo RUST_BACKTRACE=1 just test-fast`.
This can create an extra set of workspace artifacts.

Tests with the same feature requirements share an executable. Run a group
by passing its module path to libtest. Include the prefix in exact test names
and stress tests.

```sh
python3 tools/cargo-test.py test --locked --workspace --test engine -- store::
python3 tools/cargo-test.py test --locked -p blkit-transpiler --test language \
  -- graph_syntax::
```

`engine` also includes `attachments::` and `concurrency::`. The other groups
in `language` are `graph_validation::`, `nullable::` and `table_rows::`.

The CLI's `postgres_admin` suite groups legacy, migration, preparation,
rehearsal, privilege, runtime role and startup cases. Filter by the
original module name. Run these and the harness's contention cases serially
with the container engine available.

```sh
python3 tools/cargo-test.py test --locked --workspace --test postgres_admin \
  -- postgres_roles:: --test-threads=1
python3 tools/cargo-test.py test --locked --workspace --test postgres \
  -- postgres_contention:: --test-threads=1
```

Generated consumer batches use the same minimal core and serialization
features as generated library projects. Graph batches add the worker and
local persistence features. Keep isolated role checks separate so accidental
dependencies between roles still fail to compile.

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
`nix develop .#ci` for Rust-only work to avoid fetching agent and analysis
tools. Miri and the file-check environment are separate downloads.

To compare package sets on Linux, run this from the checkout root outside
the shell. Substitute your Nix system on another architecture.

```sh
nix build --no-update-lock-file --no-link \
  .#devShells.x86_64-linux.default .#devShells.x86_64-linux.ci
nix path-info --no-update-lock-file -Sh \
  .#devShells.x86_64-linux.default .#devShells.x86_64-linux.ci
```

The closure sizes above describe the referenced packages. Use
`du -sh /nix/store` to measure the actual store, including old versions,
other projects and build dependencies. For rootless Nix, run this inside
the shell. Count the Cargo target separately. The npm, uv and Cargo
download caches and container storage are separate from both figures.

### Shared target usage

Run `just storage-report` from the primary checkout before a
delivery, before full verification and after a budget stop. It shows the
allocated size of `target/`, remaining headroom, retained outputs and
estimated savings. While a guarded build is active, only the size and
headroom are available. Use `just storage-report --details` when
idle to inspect package hashes, Cargo configuration IDs, profiles, features
and last observations. Configuration and tool sizes are breakdowns of the
shared target. Only recognised Cargo units contribute to a configuration row.
Hard links count once in the total. Several checks can use the same files,
so their rows overlap.

The Cargo wrapper tracks the primary target, including runs from feature
worktrees that share it. On Linux it watches Cargo fingerprint reads and
writes and records newly created units. On macOS it reads Cargo's JSON
build messages, including cache hits and nested fixture builds. When
Cargo reports only an unhashed output, the wrapper protects matching
variants without treating them as verified replacements.

The wrapper keeps the last two successful sets per operation, recent
observations and sampled peak usage and growth under
`target/.blkit-storage/`. No command arguments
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

### Storage benchmark

From the primary checkout, take a snapshot before starting a delivery
and compare it with the result after verification and cleanup. Save both
JSON files alongside the delivery logs, outside `target/.blkit-storage/`.
Use a fresh directory for each delivery.

```sh
just storage-benchmark > "$evidence/storage-before.json"
just storage-benchmark --baseline "$evidence/storage-before.json" > "$evidence/storage-after.json"
jq '.delta, .variants["chrono-tz"]' "$evidence/storage-after.json"
```

Compare the same target and suite mix. The snapshot records HEAD, whether
the working tree is dirty and the observation time for each suite. Check
for missing suites, incomplete observations and unconfirmed runs before
attributing growth to a change.

- `target_bytes` covers the whole shared target. `verification_bytes` counts
  the union of units from the latest successful routine checks once.
- `historical_bytes` counts other Cargo units in `debug/build`. These can
  include useful ad hoc builds. Tool files and logs count toward the total.
- `peak_bytes` is the largest recorded absolute peak among the latest
  successful checks. Older runs without a recorded peak have a null value.
- `variants` shows dependency crates with multiple compiled library units,
  including metadata-only checks. Different features and dependencies can
  require distinct builds. Their combined size is an investigation lead.
- `delta` gives signed changes in bytes where both snapshots have measurements.

### Delivery cleanup

After publication and worktree removal, run these commands in the primary
checkout with the shared `target/` idle. Use the absolute path to the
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
Both log-based modes follow the history protections below.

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

The planner protects the latest successful set for each routine check
and all routine observations from the last seven days, including failed
attempts. Ad hoc commands such as filtered nextest runs protect their
observations for 48 hours. Shared units keep the longest protection. An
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

When an integration test moves from `tests/name.rs` to `tests/suite/name.rs`,
the planner requires the old source to be gone and the new module to appear
in the newer executable's compiler dependency record. That executable must
have passed full verification in the same package. For a test profile
change, use `just storage-report --details` to find the inactive profile ID.
Preview `just storage-clean --retire-test-profile "$old_profile"` and repeat
with `--apply` after review. This only considers test executables. The
compiler, features, flags and Cargo configuration must still match.

For a smaller cache between deliveries, preview
`just storage-clean --validation` and repeat with `--apply` after review.
This option expires standalone library metadata from successful feature,
lint and documentation checks after 48 hours. The seven-day verification
requirement still applies. It skips units observed by other commands and
units with compiled libraries or other outputs. The next check may have
to regenerate metadata. Normal cleanup preserves it.

### After a build environment change

If `just storage-report` shows an old Cargo configuration ID, inspect its
units with `--details`. Preview that ID separately and review every proposed
replacement before applying. Substitute the decimal ID from the report.

```sh
just storage-clean --retire-config "$old_id"
just storage-clean --retire-config "$old_id" --apply
```

This mode keeps the verification, age and history protections above. It
refuses an ID still seen in the latest required runs. Only the Cargo
configuration hash may differ. The compiler, source, version, features,
profile, target and flags must all match. A configuration's total size
can greatly exceed the space eligible for cleanup.

### Temporary tool outputs

Stop tool and test runs and close other worktrees first. Preview with
`just tooling-clean`, inspect the paths, then use `just tooling-clean --apply`.
This separate cleanup requires an idle primary target. It keeps files
modified or created within the last seven days and skips linked files.
It can retire recognised coverage and Miri build products, legacy Zig
object files and browser runtime binaries under `target/delivery.*/browser/`.
Rerunning these tools may require rebuilding or reinstalling their binaries.
Coverage data, screenshots, logs, scripts, Node dependencies and semver
source snapshots stay in place. The tool sizes in `just storage-report`
include those retained files.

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

The cleanup commands recognise the pinned toolchain's debug outputs,
including ELF binaries on Linux and thin arm64 Mach-O binaries and
`.dylib` libraries on macOS. On macOS the tools use the system `ps` and
`lsof` to check for active builds and tests before removing files.
They leave universal binaries and `.dSYM` bundles in place.
`clean-delivery` leaves dependencies, linked files, unknown outputs, logs and failed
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
- **Miri** — From outside the default shell, enter `nix develop .#miri` for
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
