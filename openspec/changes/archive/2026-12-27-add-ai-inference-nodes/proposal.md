# Proposal

## Why

AI inference has its own set of concepts and configuration options. A dedicated AI inference node allows BLKit to expose these through simple, intuitive attributes that align with how process authors think about AI inference.

This makes processes easier to author, understand and maintain while abstracting away provider-specific implementation details.

## What Changes

- Add one `ai_task` peer and scoped `ai_service` declarations. Compile prompts, explicit typed bindings, outcome-specific routes and output schemas to Rust. Keep model selection and credentials outside source.
- Allow explicit start and reply file selection and private generated attachments derived from validated results. Restrict inference to supplied data with no agent tools, coding CLIs or ambient process access.
- Reuse worker scheduling, durable reservations, cancellation and claim fencing. Publish checked results once and distinguish failed, refused and uncertain calls.
- Extend `blkit test` and `blkit run --mock` with deterministic AI fixtures. Provide offline examples with and without attachments and a worker adapter interface. Live providers arrive in the next two changes.

## Capabilities

### New Capabilities
- `ai-inference` covers the provider-neutral request, schema, output validation and data boundary.

### Modified Capabilities
- `business-language` adds scoped AI declarations, typed file bindings and outcome availability.
- `process-attachments` adds private file selection and generated artifacts.
- `process-runtime` adds activation-bound inference and recovery.
- `distributed-execution` fences inference and generated files across handoffs.
- `project-build` selects inference support by generated role.
- `process-testing` adds AI fixtures, attachment inputs and invocation assertions.
- `user-documentation` adds a runnable guide to restricted inference.

## Impact

This is the first of three deliveries. It touches the transpiler, core graph and stores, worker generation, CLI test runner, attachment storage and Zensical site. Generated files require narrowly scoped object-store access on producing workers. Preserve existing ingress grants, HTTP behaviour and process identities. No vendor account, cloud sign-up, model download or paid inference is required.
