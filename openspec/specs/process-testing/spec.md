# process-testing Specification

## Purpose

Let BLKit users test a business process with representative inputs, replies and external service behavior in a repeatable local run.

## Requirements

### Requirement: Test declarations resolve against the application
The test command SHALL discover visible `*.test.bl` files recursively with the project's usual hidden and target directory exclusions. A test SHALL have a project-unique name, a process in the file's namespace and version, one typed start input, optional ordered replies, exactly one terminal expectation and optional start and reply file fixtures and optional HTTP and AI invocation assertions. Test declarations SHALL NOT supply business definitions or change production resolution. Static errors SHALL identify the file and offending declaration before any case runs.

#### Scenario: Validate a real process
- **WHEN** a case names a process in another file with the same namespace and version and supplies all start fields with compatible literals
- **THEN** BLKit validates the case against its compiled interface and can run it without mocks if it makes no outbound calls

#### Scenario: Reject mistakes before execution
- **WHEN** case names collide or a case has an unknown process, incorrect version, missing input, extra field, wrong type, invalid reply schema or incompatible expected result
- **THEN** the command identifies the error and starts no cases

#### Scenario: Keep test declarations separate
- **WHEN** a test file contains a replacement business declaration or a production source includes a test declaration
- **THEN** the corresponding validation rejects that declaration rather than replacing the process under test

#### Scenario: Count AI calls
- **WHEN** a case asserts `expect calls analyse_document 0;` on an unselected branch
- **THEN** the case passes only if that AI peer is never invoked

### Requirement: Cases run the real generated process in isolation
The runner SHALL use generated Rust and the local execution engine, with fresh state, request identifiers, fixture positions and invocation counts for each case. It SHALL impose a finite deadline per case, independent of the process deadline. It SHALL leave application files, generated deployment output and existing databases unchanged and clean up test workers and temporary state after success or failure.

#### Scenario: Repeat a suite
- **WHEN** two cases use the same process and inputs, or the same suite runs twice
- **THEN** each starts from its own initial state with no previous replies, calls or results visible

#### Scenario: A remote project runs locally
- **WHEN** the project's deployment target uses remote persistence and application sources are available
- **THEN** tests run without PostgreSQL, cloud attachments or deployment credentials and leave the selected target intact

#### Scenario: Stalled process
- **WHEN** a case cannot reach its next expected request or outcome before the case deadline
- **THEN** it fails with the last observed state, cleans up and allows later independent cases to run

### Requirement: Test replies and business outcomes
Each reply SHALL target a uniquely outstanding request from the specified root process peer, using the runtime request identity and ordinary response validation. The runner SHALL wait for the requested peer regardless of the order in which concurrent requests appear. Completion SHALL require consumption of every scripted reply. The runner SHALL compare typed success values structurally or check the declared exceptional status and named terminal where applicable. A runner or fixture error SHALL never satisfy an expected process outcome.

#### Scenario: Parallel human decisions
- **WHEN** HR and IT requests are outstanding and two cases answer them in opposite orders
- **THEN** the replies go to the intended requests and each case verifies the resulting readiness decision

#### Scenario: Reply cannot be applied
- **WHEN** more than one outstanding request matches a peer, a process ends with unused replies or an expected request never appears
- **THEN** the case fails with the relevant step and process state

#### Scenario: Outcomes differ
- **WHEN** a process returns a wrong record field, a list in a different order or a different terminal name
- **THEN** the case fails even if execution itself completed successfully

#### Scenario: Expected business rejection
- **WHEN** the case expects a named business error and that event terminates the instance
- **THEN** the case passes only if the status, terminal name and remaining assertions agree

### Requirement: Automated cases never call a live business API
The test runner SHALL use the mock-only transport defined by outbound HTTP for every case. A case SHALL select zero or more explicit project-contained `*.mock.bl` files relative to its test file. No selection means no available mocks. Each HTTP invocation assertion SHALL compare an exact nonnegative count against attempted sends for the named peer in that case, including retries and excluding unselected branches. The runner SHALL fail a case for missing, ambiguous or exhausted responses even if the process handles HTTP failures.

#### Scenario: Same inputs with different answers
- **WHEN** two cases select different fixtures for the same carrier and parcel
- **THEN** each observes only its own responses and neither contacts a real provider

#### Scenario: Retry count
- **WHEN** a fixture yields 503 twice and 200 once and the case expects three calls
- **THEN** the count passes only for three actual attempts and the final result must also match

#### Scenario: No calls allowed
- **WHEN** the process rejects an order before reaching its HTTP peer and the case asserts zero calls
- **THEN** no fixture is required, and reaching that peer unexpectedly fails the case without a live send

#### Scenario: Invalid fixture selection
- **WHEN** a fixture path is missing, resolves outside the project, selects a production source or repeats a file in one case
- **THEN** the suite fails validation before any case executes

### Requirement: Inference tests are deterministic and isolated
`blkit test` and `blkit run --mock` SHALL use only mock inference. Support `*.mock.bl` scripts matched on typed inputs and selected file content, ordered typed answers, invalid payloads, refusal, timeout and uncertainty. Cases SHALL use explicit `use_mock` selection, isolated counters and project-contained file fixtures. Missing, ambiguous or exhausted matches SHALL be fixture errors even when the process handles failure. No mock path SHALL access live credentials, issue provider requests, spawn a coding CLI or contact a local model.

#### Scenario: Same data, different outcomes
- **WHEN** two cases select different responses for identical inputs
- **THEN** each observes its own answer and call count, even with live configuration present

#### Scenario: Missing mock
- **WHEN** a selected branch invokes an unconfigured model fixture
- **THEN** the case fails even if it expects failure and no live request occurs

#### Scenario: File escapes the project
- **WHEN** a fixture file resolves outside the project through traversal or a symlink
- **THEN** the suite fails validation before executing a case
