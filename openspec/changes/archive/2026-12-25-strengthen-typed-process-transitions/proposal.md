# Proposal

## Why

The shared executor currently accepts an activation ID and a scope-wide payload independently. Rust can accept a completion from another task, even when the tasks have different roles, and some errors surface only after partial results are committed.

## What Changes

- Tie executable work to its permitted completion and the originating activation. Keep producers distinct even when their Rust output types are equal.
- Separate runnable work, waits, continuations, replies and child outcomes. Bundle the metadata needed for batch items and split generations.
- Restrict construction of live state to validated starts and restores. Retain runtime checks for freshness, claim ownership and persisted data.

## Capabilities

### New Capabilities

### Modified Capabilities

- `process-runtime` requires typed transition construction, safe dispatch and checked restoration in the local and distributed executors.

## Impact

The core graph API, generated Rust, worker dispatch and handwritten graph fixtures change together. Scheduling stays shared across compiled scopes. HTTP, request inspection, cancellation and durable execution semantics continue to apply.
