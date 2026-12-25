# Design

## Context

`compiled_graph.rs` exposes a live state alias of the serializable checkpoint, independently optional item fields and completions taking an ID and a scope-wide value. `runtime/scheduler.rs` represents synchronous and asynchronous calls as two options. Generated code has typed bindings but the node/result pairing can still be assembled incorrectly.

## Goals / Non-Goals

Make illegal producer and transition combinations unavailable to safe Rust callers. Keep one scheduler and one execution path for generated processes and handwritten fixtures. Preserve runtime validation of dynamic identities, time, claims and untrusted snapshots. No requirement to migrate checkpoints from older software.

## Decisions

### Pair a task with its result constructor

Give distinct generated producers nominal types, even where payloads have equal Rust representations. A typed work handle owns the transition context and produces an opaque completion through its declared operation. Bind the result constructor to that handle before erasing heterogeneous work for the queue. Use separate alternatives for sync and async work and distinct roles for branch parts, end results, items, aggregates, child calls and replies. Remove public raw ID plus payload mutation paths. A generic result type on its own cannot distinguish two Number producers.

Dispatch consumes a completion carrying its activation and nested path. Check live membership, process identity, attempt and generation where applicable before updating history or a partial batch. Two visits to the same producer share a static type, so late or duplicate results require dynamic checks. Provide a typed single-step path to exercise out-of-order completion in fixtures.

### Keep live state opaque

Separate the portable checkpoint from live execution. Model runnable work, pending continuations, waits, requests and child calls with required data per kind. Store batch identity, item position and input together and pair each branch with its split and generation. Represent a newly reached child separately from one with initialized child state. Keep successful and exceptional termination mutually exclusive.

Use validated constructors for starts and restoration. Check active roles, route membership, saved child and batch references and legal terminal states before exposing executable state. Stores and graph-free APIs continue to inspect request and control metadata. Keep checkpoint commits ahead of dependent dispatch and retain cancellation, retry and claim fencing in the shared executor.

## Risks / Trade-offs

- Scope erasure can leak a back door to raw completion. Compile negative consumers against the public API and inspect every registration and worker path.
- Live and portable representations can drift. Test round trips and corruption for every new transition shape, including valid data moved to the wrong place.
- The change touches multiple fixtures and backends. Compile one generated graph and one handwritten graph early. Rebase after the table change and use its declared types for table-bearing work.
