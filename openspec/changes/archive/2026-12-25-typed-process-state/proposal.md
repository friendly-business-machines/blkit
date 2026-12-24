# Proposal

## Why

BLKit checks process bindings during transpilation, then generated graph callbacks exchange JSON values at runtime. The Rust compiler should also check the handoff from producer to consumer so execution can carry the value directly.

## What Changes

- Generate typed Rust inputs, outputs, and state for .bl processes. Use the declared Rust types for task bindings, gateway expressions and joins, loops, waits, multi-instance tasks, subprocess calls, and terminal results.
- Decode external JSON inputs and replies into the compiled process types. Serialize typed state when saving a checkpoint and restore it when execution resumes.
- **BREAKING** for in-flight instances saved by earlier builds. The checkpoint format can follow the generated Rust state directly. Workers must resume checkpoints written by the current runtime for the matching process without repeating committed work.
- **BREAKING** Replace the JSON-backed graph API with a single typed execution interface. Remove the handwritten JSON graph execution path. Generated multi-output decisions return a Rust struct to both direct callers and process steps.

## Capabilities

### New Capabilities

### Modified Capabilities

- process-runtime gains compile-time checked value transfer for generated processes and typed checkpoint restoration.

## Impact

The change spans the transpiler, generated registration and execution interfaces, and the scheduler and checkpoint paths shared by local and distributed workers. Update BLKit's own callers, test fixtures, development harness, and reference examples to use the typed API. Development instances saved in an unsupported format may need to be started again.
