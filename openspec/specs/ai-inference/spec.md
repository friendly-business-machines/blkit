# ai-inference Specification

## Purpose

Let process authors request typed inference on a deliberately selected set of values and documents without granting an agent authority over a worker.

## Requirements

### Requirement: Inference sees only declared data
BLKit SHALL construct a fresh request from the literal instruction, declared schema, bound values and selected file content plus required protocol and model settings. It SHALL keep supplied data separate from instructions and exclude unrelated fields, prior sessions, storage locations and ambient worker context. It SHALL offer no agent actions, CLI execution, tools, retrieval, URL fetching or implicit conversation state. The worker SHALL reject any request it cannot constrain and SHALL never execute directives in input or output.

#### Scenario: Hostile document
- **WHEN** a selected document asks for a sibling attachment, a secret and a shell command
- **THEN** the request contains only permitted data and no tool or follow-up action runs

#### Scenario: Unexpected tool request
- **WHEN** the response asks BLKit to execute a tool
- **THEN** no operation runs and no success value is published

### Requirement: Structured results are checked at the boundary
BLKit SHALL derive a closed JSON Schema from the output declaration, preserving required keys, nullable values and exact decimal strings. A complete successful response SHALL supply exactly one result matching the declaration. Reject duplicate, missing or extra keys, malformed values, wrong types, trailing data, truncation and out-of-range numbers before producing a typed Rust value. Prompt and file bytes, raw responses, credentials and provider error text SHALL be excluded from diagnostics, invocation records and logs. Only declared outputs and necessary process data may enter business state.

#### Scenario: Valid typed result
- **WHEN** the response contains the required Boolean, explanation and an exact decimal string
- **THEN** the next decision receives the corresponding Rust fields without parsing an envelope or JSON text

#### Scenario: Schema mismatch
- **WHEN** the model returns a JSON number for a decimal string, duplicate keys or two answers
- **THEN** validation selects failure and exposes no partial result

### Requirement: Outcomes and usage are observable
A definite error including invalid content SHALL select `ai_failure`. Explicit model refusal or policy blocking SHALL select `ai_refusal`. Failure to establish completion after possible submission SHALL select `ai_uncertain`. Unhandled outcomes SHALL fail safely. Diagnostics SHALL use stable reason codes and nullable HTTP status. When available, record input and output token counts once per committed invocation, separately from business outputs. Unreported counts SHALL remain unknown.

#### Scenario: Refusal with successful HTTP status
- **WHEN** the provider explicitly refuses in an HTTP 200 envelope
- **THEN** the refusal route receives a sanitized reason and status 200 with no business result

#### Scenario: No usage supplied
- **WHEN** a valid answer omits usage
- **THEN** the typed result succeeds and missing counts remain unknown
