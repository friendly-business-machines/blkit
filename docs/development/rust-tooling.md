# Rust tooling

Use `fd` to locate paths, `rg` for text and `ast-grep` for Rust patterns.
Start with relevant symbols and use Serena for outlines, definitions and
references when available. Check macros, generated Rust strings and `.bl`
fixtures with `rg` as semantic references can miss them.

Use `rtk` only for optional previews. It can omit matches, hunks and
diagnostic details. Keep required verification commands unchanged.

## Optional CodeGraph trial

Start in the worktree you intend to inspect. The mise task pins CodeGraph
and disables telemetry and update checks. Initialise once per worktree.
The index stays in the self-ignored `.codegraph/` directory. The launcher
checks for a local index so a new feature worktree under `.worktree/`
cannot silently use the primary checkout's index.

```sh
mise run codegraph -- init --yes --local-only
mise run codegraph -- status
codex -c mcp_servers.codegraph.enabled=true
```

The project MCP entry is opt-in for each Codex session. It exposes
exploration, caller, callee, impact and status queries. Check the reported
project path before following references. The server watches files while
connected. After switching revisions or working offline, run
`mise run codegraph -- sync` before relying on CLI results.

Start with a symbol name when you have one. A broad exploration can
return thousands of characters of source. Limit the file count or use
`callers` when you only need references. These CLI examples also work
outside an MCP session.

```sh
# Before proposing a change, compare the two reply consumers.
mise run codegraph -- explore --max-files 2 consume_response
# Before editing, find callers that a change could affect.
mise run codegraph -- impact accept_response_with_attachments
# During independent review, trace both local and PostgreSQL consumers.
mise run codegraph -- callers consume_response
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

- `mise run lint` runs the same Rust lint checks as pull request CI.
  It checks formatting, then runs Clippy with warnings denied for the CLI
  in isolation and for the workspace with all targets and features enabled.
  Without mise, run
  `sh scripts/check-rust.sh`.
- `mise run lint-features` checks minimal core and the local runtime
  separately. Use it for changes to Cargo features or conditional code.
  A workspace build combines features and can hide configuration errors.
- `mise run lint-docs` builds workspace documentation and rejects broken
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
  fixtures. Use `mise run test-fast` for source checks and
  `mise run test-generated <name>` for a selected generated consumer.
  When a batch fails, inspect its first Rust diagnostic and isolate the
  relevant consumer before counting independent defects.
- For each new persisted field, exercise a valid round trip and a valid
  value in the wrong location, such as another activation or branch.
  Verify recovery rejects incompatible data before dispatch and preserves
  committed progress. Include restart and handoff when both are affected.

### Property tests

Proptest runs as a development dependency in the transpiler and core.
`mise run test-fast` checks exact scientific notation and rejects excess
mantissa precision. The local workspace suite also varies batch inputs,
completion order and checkpoint position across sequential and parallel
execution. It checks that restoration preserves output order and skips
committed items.

Use `PROPTEST_CASES=1024 mise run test-fast` for a deeper compiler check.
When a property fails, save the minimal example and the reported seed.
Keep relevant regression seeds alongside the tests and add a focused
example when it clarifies the invariant.

### Stress tests

For changes to scheduling, cancellation or worker ownership, repeat the
affected test before long verification runs. Use the exact Rust name,
including any module path. The optional second argument is a positive
count and defaults to 12.

```sh
mise run test-stress cancelling_async_task_drops_its_pending_future 3
# Requires the container services used by the full suite.
mise run test-stress distributed_takeover_keeps_prior_cycle_activation_committed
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

### Delivery cleanup

After publication and worktree removal, run these commands in the primary
Linux checkout with the shared `target/` idle. Use the absolute path to the
[passing workspace log](openspec-delivery.md#integrate-and-publish).
Review the file list and reasons before applying. Save the output alongside
the delivery evidence.

```sh
mise run clean-delivery -- --test-log "$full_log"
mise run clean-delivery -- --test-log "$full_log" --apply
```

By default the command previews BLKit libraries and Rust metadata whose
compiler records point to a missing, unregistered `.worktree/` checkout.
The log adds integration-test executables over 24 hours old when a newer
executable for the same package and test passed. The log must end with
`cargo-test-exit=0`. Omit `--test-log` if another worktree is registered or
the log is unavailable. Defer cleanup while builds or tests are running.

The command recognises the pinned toolchain's Linux debug output layout.
It leaves dependencies, linked files, unknown outputs, logs and failed
test scratch directories in place. If the command cannot establish
ownership or obtain the locks, record what it skipped and why. Never
clear the shared target or container storage to meet a budget.

## Targeted analysis

Run `mise install` to install the pinned tools. These checks are on demand.
They run separately from the standard lint pass.

- **Dependencies** — After manifest or lockfile changes, run `mise run audit`
  for RustSec advisories, bans and sources across the locked workspace.
  Check network access if the advisory database cannot refresh. Review each
  match against the versions and features in use. `mise run licenses` lists
  dependencies by licence for review. The project has no licence allowlist.
- **Features** — For changes to core features or optional dependencies, run
  `mise run check-features`. It compiles each feature individually, as well
  as minimal and all-feature builds. Keep `lint-features` for strict Clippy
  on representative combinations.
- **Coverage** — Use `mise run coverage blkit-transpiler` to identify gaps
  in one package's library unit tests. This excludes integration and
  generated-consumer tests.
- **Miri** — Run `mise run miri-setup` once to install the pinned nightly
  and prepare its sysroot. For unsafe code or suspected undefined behaviour,
  select a small, isolated library test with
  `mise run miri blkit-transpiler failed_alternative_does_not_discard_valid_branch`.
  Check that the filter matched a test.
- **Mutation testing** — Use `mise run mutants <file> [pattern]` on a
  library source file. Pass a repository-relative path and an optional
  regular expression to narrow the mutations. One worker tests a scratch
  copy with the package's library tests by default. Review survivors in
  `mutants.out/` and rerun with a relevant integration target before adding
  assertions. For example, this checks the compiler's identifier helper.

  ```sh
  mise run mutants --test language crates/blkit-transpiler/src/compiler.rs \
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
