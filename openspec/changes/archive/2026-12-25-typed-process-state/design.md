# Design

## Context

The transpiler checks process bindings before emitting Rust. Decision wrappers currently deserialize bound values from the graph value map and serialize the result into that map. Runtime activations, partial joins, multi-instance progress, and child checkpoints also use that representation. The local and distributed workers share graph execution and persist checkpoints before dependent dispatch. A distributed API can inspect input requests and reconcile control state without executable graphs.

## Goals / Non-Goals

**Goals**

- Carry the declared Rust types across generated process execution, including subprocess boundaries.
- Retain one implementation of scheduling, retry, cancellation, wait, deadline, and activation rules.
- Restore the generated Rust state after a restart or worker handoff without replaying committed work.

**Non-Goals**

- Changes to the .bl type system or expression semantics. Explicitly dynamic types and table operations retain their existing representations and validation.
- New process syntax, HTTP formats, or migration of checkpoints from earlier builds.

## Decisions

### Generate typed port fields and typed operations

Emit a start input record, per-node output fields, and a typed normal result for each process. Generate one public result struct per multi-output decision, with a typed field for each port. Direct Rust callers and process bindings use the same function and result type. Generated bindings read the producer's typed field and pass it to the consumer's declared parameter. Preserve existing conditional availability and binding selection, including the distinction between an unavailable port and a present nullable value. Validate data availability with the scheduler's existing activation rules.

Build AND results as their declared record, OR results as ordered typed lists, and XOR results as the selected branch's declared type. Keep per-branch values and per-activation outputs typed through merging, repetitions, and ordered batch collection. Generate typed subprocess argument and result adapters where the compiler resolves the child in the same declaration scope. A dynamic graph value enum at every binding would shift type checks to runtime pattern matches, so local transfers use concrete fields and function signatures.

### Keep execution typed under the shared scheduler

Parameterize graph transitions and the live execution state over the generated state and operations. The scheduler owns activation identities, branch and join progress, concurrency, cancellation, and commit ordering. Generated code supplies typed operations for evaluating nodes and moving their outputs through that state. A closed generated enum can represent the different frame or work kinds that the scheduler queues. Match the kind when dispatching the work and use the matched fields at the bindings. Keep joins, multi-instance item handling, and subprocess input and output conversion in typed operations. Replace the handwritten JSON graph path with this typed interface throughout the registry, workers, and test fixtures.

Erase the executable type at the registry and worker interface so different generated processes can run in one worker. Keep the state of a generated process and its compiled subprocesses inside the typed execution implementation. Avoid downcasts or generic JSON conversion at bindings. A separate generated scheduler would duplicate the recovery and concurrency rules.

### Encode snapshots at the persistence boundary

Derive the snapshot layout from the generated Rust state. Serialize that state at commit time and continue using the live typed values after the commit succeeds. Include a format identifier and keep control metadata, child metadata, and outstanding request schemas readable by the stores and graph-free API. This lets the API inspect requests and reconcile control state without loading user types.

On resume, check the format and process identity before restoring typed state. Validate values in ready, pending and waiting activations, committed history, joins, multi-instance progress, and child checkpoints. Preserve activation IDs, route generations, attempt metadata, deadlines, and wait times. Report unsupported formats and invalid data before dispatch, with process and port or activation context where available. Validate user input and input-request replies when they enter typed state, and serialize terminal data when exposing the outcome.

## Risks / Trade-offs

- Typed state and a portable snapshot coexist during commits. Keep conversion at the storage boundary and test that dispatch after a successful commit reuses live typed state.
- A process may have several activations of the same node in different branches or generations. Test typed joins, loops, batches, and child calls under interruption and recovery to catch accidental sharing.
- Handwritten test graphs exercise timing, cancellation, failures, and recovery. Use typed fixtures that preserve control over those events and exercise the same scheduler as generated programs.
- Generated identifiers and output types can collide with authored names. Reuse the transpiler's name allocation and exercise multi-scope and multi-port generated builds.

## Rust API and examples

Document the typed registration interface and direct calls to generated decisions. Compile the examples with the matching transpiler and runtime. Document how a worker reports an unsupported checkpoint and leaves the saved progress intact.
