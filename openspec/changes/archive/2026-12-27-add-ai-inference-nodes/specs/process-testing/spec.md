## MODIFIED Requirements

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

## ADDED Requirements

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
