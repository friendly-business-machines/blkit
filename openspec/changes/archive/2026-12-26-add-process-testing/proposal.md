# Proposal

## Why

A project author should be able to run their own examples as regression tests before shipping a rule change. Today the BLKit repository tests published examples with a Rust harness, while an application author must write a separate driver to submit cases, answer requests and check outcomes.

## What Changes

- Add `blkit test [PROJECT_DIR] [--case NAME]` to discover, validate and run named cases from `*.test.bl` files. Report a result per case and a machine-usable exit status.
- Let authors provide typed inputs, answer outstanding requests, check normal results and exceptional outcomes and verify how often an HTTP peer ran.
- Execute the generated business code with isolated local state, a finite case deadline and no live outbound transport. Pure processes need no fixtures. Cases calling HTTP can select different mock files for identical inputs.
- Show a passing case, a deliberate regression and a recovery from a transient provider failure in the user guide.

## Capabilities

### New Capabilities

- `process-testing` defines test files, static validation, per-case execution, mock selection, reply handling and assertions.

### Modified Capabilities

- `cli-experience` adds the test command, filtering, reporting and exit behavior.

## Impact

The change affects the distributable CLI, transpiler, generated test runner, integration tests and user documentation. It builds on `add-http-request-node` for fixture file separation, the isolated local runner and mock transport. Apply that change first. No HTTP service declaration is needed to test an ordinary process.

The test command invokes Cargo in an isolated build area. It leaves the deployment target, generated project and application data unchanged. Existing production commands retain their behavior.
