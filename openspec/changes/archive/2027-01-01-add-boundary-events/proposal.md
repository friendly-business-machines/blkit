# Proposal

## Why

Gateways evaluate data when execution reaches them. Existing outcome routes handle selected failures after a call finishes. Process authors also need to react while an activity is running or suspended. Boundary events let authors attach a condition, timer or modeled error handler to an activity and specify how execution continues when it fires.

## What Changes

- Declare named conditional, timer and error events on activities. A process enables an event with `flow <activity>.<event> -> <target>;`.
- Evaluate typed conditions on entry and as relevant data becomes available or changes, including committed results from parallel branches. Persist one-shot timers across waits, retries and worker handovers.
- Allow conditions and timers to interrupt the activity or start an additional branch. Error events interrupt and can select a specific modeled outcome. Keep existing `on` routes and their existing behavior in unchanged graphs.
- Validate attachment, reachability, branches and typed data availability at compilation. Serialize firing with replies, completions, cancellation and deadlines. Preserve outbound replay safeguards.
- Cover direct Rust execution, local and distributed workers, offline examples and operator-visible request changes. Keep ML Nodes and their failure taxonomy in a separate change.

## Capabilities

### New Capabilities

- `boundary-events` defines when subscriptions become active, when each kind fires and how execution continues.

### Modified Capabilities

- `business-language` adds attached declarations, qualified control edges and checks for event expressions and routes.
- `process-runtime` coordinates durable events, branch completion, outstanding requests and recovery.
- `distributed-execution` permits scheduled wake-ups alongside unanswered requests and fences competing transitions.
- `user-documentation` teaches authors to choose and test each event type.

## Impact

The transpiler, generated Rust graphs, core scheduler, checkpoint validation, Turso and PostgreSQL persistence, request notifications and tests are affected. Existing sources retain their semantics. Workers handling new graphs need matching runtime and checkpoint support. No external event broker, new API endpoint or Python dependency is required.
