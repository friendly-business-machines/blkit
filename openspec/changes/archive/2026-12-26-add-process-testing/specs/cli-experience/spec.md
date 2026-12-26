# CLI experience

## ADDED Requirements

### Requirement: Run project tests from the CLI
The distributable CLI SHALL support `blkit test [PROJECT_DIR] [--case NAME]` with the current directory as default and an exact, case-sensitive name filter. It SHALL expose help and completions and reject invalid arguments before building. It SHALL discover tests in stable project-relative path and declaration order, validate the suite before execution and run all selected valid cases unless a suite-level failure prevents execution.

#### Scenario: Run a suite from another directory
- **WHEN** an author runs `blkit test ./orders` from the parent directory
- **THEN** BLKit uses that project's sources and fixtures, runs each case once and reports results in discovery order

#### Scenario: Select a case
- **WHEN** an author runs `blkit test --case carrier_retry`
- **THEN** only the named case executes after validation of the suite

#### Scenario: No tests selected
- **WHEN** the project has no cases, no executable sources or no match for the supplied name
- **THEN** the command exits nonzero with a diagnostic explaining the empty selection and does not report success

#### Scenario: Discover the command
- **WHEN** the user requests help or shell completions
- **THEN** the command and filter are discoverable without building or executing a project

### Requirement: Test reports support automation
The CLI SHALL emit stable per-case pass or fail lines and final counts to stdout for a completed run. It SHALL report actionable failure diagnostics on stderr, including case, file, available source location and failure category. It SHALL distinguish validation and build failures from case failures. It SHALL exit zero only if at least one case executed and every selected case passed. It SHALL keep redirected output free of styling and avoid exposing secrets, raw provider data or complete process payloads.

#### Scenario: One failing assertion
- **WHEN** a result assertion fails and two subsequent cases pass
- **THEN** the report states two passes and one failure, stderr identifies the assertion and differing field, and the command exits nonzero

#### Scenario: Suite cannot build
- **WHEN** the generated runner fails to compile
- **THEN** the CLI reports the build failure, exits nonzero and does not label any case as passed

#### Scenario: Successful automation
- **WHEN** all selected cases pass with output redirected
- **THEN** the summary includes the selected count and zero failures, the exit code is zero and no progress frames or ANSI styling appear
