# Proposal

## Why

A shipping process can calculate a price or wait for someone to supply it, but it cannot ask a carrier for a live quote from `.bl`. Adding a typed outbound call lets a process use that answer directly and makes the risk of repeating an external action explicit when a worker stops mid-call.

## What Changes

- Add a named `http_request` peer with typed inputs, a declared service and fixed root-relative path, GET query parameters or a POST JSON body, and one typed JSON response. Use ordinary `flow` and `bind` statements.
- Check mappings and route availability before generating Rust. Validate the provider's response at the network boundary and pass a typed result to downstream nodes.
- Resolve each named service to an allowed HTTPS base URL and optional bearer token file at worker startup. Deploy the same compiled application in development, staging and production. Reject missing configuration or an endpoint change during recovery.
- Support bounded asynchronous calls, configurable timeouts and retries, and separate routes for a failed call and an uncertain external effect.
- Save intent before sending and commit the outcome before advancing. Reuse a stable key for a provider that supports deduplication. A single-attempt POST with an unknown outcome requires reconciliation.
- Add input-matched `*.mock.bl` fixtures and `blkit run --mock` for isolated local development. Simulate responses, delays, transport failures and retry sequences through the real response decoder. Never contact a provider in mock mode.
- Reserve `*.test.bl` and `*.mock.bl` for development. The separate `add-process-testing` proposal adds `blkit test` and consumes the same mock engine and invocation records.
- Document and test a shipping quote from a local test provider, including malformed responses, interrupted calls and recovery on another worker.

## Capabilities

### New Capabilities

- `outbound-http` defines the HTTP exchange, environment-specific configuration, failure classification, limits and mock behavior.

### Modified Capabilities

- `business-language` allows named services, typed HTTP peers, request mappings and outcome-specific bindings.
- `process-runtime` executes calls under existing task limits and records attempts, retry waits and outcomes durably.
- `distributed-execution` fences dispatch and prevents destination changes across worker handoffs.
- `project-build` excludes development fixtures and selects the outbound client for executing roles that need it while preserving the separation of API and worker builds.

## Impact

The work spans the transpiler, generated Rust, core graph and scheduler, local and PostgreSQL checkpoints, deployment manifests, integration tests and user guide. Operators configure trusted destinations and any credentials on executing workers. Providers determine whether repeated requests with the same key have one effect. BLKit cannot promise exactly-once delivery to another system.

Existing `input_request` nodes still wait for client replies. The process control API and worker identity remain unchanged.
