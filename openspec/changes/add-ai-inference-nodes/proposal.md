# Proposal

## Why

A process author should be able to ask for an invoice assessment using only the documents and values they bind. Today a generic HTTP task expects a wire response matching the business type and has no way to select an uploaded file, request a response schema or recognise a model refusal.

## What Changes

- Add one `ai_task` peer and scoped `ai_service` declarations. Compile prompts, explicit typed bindings, outcome-specific routes and output schemas to Rust. Keep model selection and credentials outside source.
- Allow explicit start and reply file selection and private generated attachments derived from validated results. Restrict inference to supplied data with no agent tools, coding CLIs or ambient process access.
- Reuse worker scheduling, durable reservations, cancellation and claim fencing. Publish checked results once and distinguish failed, refused and uncertain calls.
- Extend `blkit test` and `blkit run --mock` with deterministic AI fixtures. Ship an offline invoice example and a worker adapter interface. Live providers arrive in the next two changes.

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
