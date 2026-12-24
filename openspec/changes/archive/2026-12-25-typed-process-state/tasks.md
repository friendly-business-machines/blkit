# Tasks

## 1. Shared execution and checkpoint boundary

- [x] 1.1 Introduce typed executable registration and parameterize graph transitions over typed activation state and operations. Port the core engine and concurrency fixtures to this interface. Run their tests for readiness, cancellation, and commit ordering.
- [x] 1.2 Serialize typed state at the persistence boundary in local and distributed execution. Retain claim fencing and graph-free control and request inspection. Test committing a snapshot, continuing from live state, and restoring the saved snapshot without replay. Update the checkpoint guidance in docs/reference.md to describe the format break and unsupported checkpoint errors.

## 2. Generated typed execution

- [x] 2.1 Generate typed start records, decision outputs, per-node state, bindings, route operands, and end results. Compile a direct Rust call that reads typed fields from the same multi-output decision used by a process. Verify a generated chain with record, list, and nullable ports, a multi-port decision, and a deliberate Rust type mismatch rejected by Cargo. Test that the generated binding paths have no JSON conversion.
- [x] 2.2 Generate typed gateway joins, repeated activations, and multi-instance item and result handling. Extend generated tests to exercise heterogeneous AND branches, selected OR branches in order, XOR alternatives, empty and parallel batches, and loop or join generation recovery.
- [x] 2.3 Generate typed subprocess arguments and returns, wait expressions, and input-request responses. Verify typed child and parent bindings across concurrent and recovered activations, typed reply intake, and unchanged wait and terminal behavior in generated tests.
- [x] 2.4 Use typed registration throughout direct transpilation, generated projects, local and distributed workers, and the development harness. Verify multiple declaration scopes and build each entry point. Document the typed Rust API in docs/reference.md and compile the examples.
- [x] 2.5 Port all remaining internal callers and handwritten test graphs to the typed interface, including CLI and development harness fixtures. Remove the JSON graph execution path and any direct-call compatibility wrappers. Verify the affected suites preserve their coverage and safety assertions, and inspect generated code and the registry for any remaining fallback paths.

## 3. Recovery and delivery verification

- [x] 3.1 Verify checkpoint round trips with the typed executor. Cover committed outputs, pending activations, partial joins and batches, waits, input requests, and child state. Assert that unsupported formats and incompatible values fail with context before dispatch and preserve saved progress.
- [x] 3.2 Run generated Rust, lint, container-free workspace, and full container-backed checks per project instructions. Exercise local restart and distributed takeover using generated typed processes and check version matching, claim fencing, and no replay of committed work.
- [x] 3.3 Obtain four independent read-only reviews of the same completed diff using .agents/reviews/review-rust-project/SKILL.md, .agents/reviews/review-rust-microsoft/SKILL.md, .agents/reviews/review-rust-google/SKILL.md, and .agents/reviews/rust-skills/SKILL.md. Keep reviewers blind to each other's findings. The parent adjudicates every finding and disagreement against the code and sources, records decisions and reasons, implements accepted fixes, and re-verifies affected work. Complete this task only after all these steps finish.
