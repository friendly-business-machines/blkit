# Tasks

## 1. Work and completion types

- [x] 1.1 Start with generated Rust probes exposing raw ID and result pairing. Introduce node-specific work and opaque completions. Compile a positive consumer and handwritten graph early, then require targeted compiler errors for swapping same-type producers and constructing an arbitrary completion.
- [x] 1.2 Separate task, batch, join, end, child and reply roles in generator and core operations. Add negative compile tests for role swaps and missing batch metadata. Verify valid synchronous, asynchronous and single-step out-of-order execution, including typed tables.
- [x] 1.3 Update the shared scheduler and nested child handling to consume bound results. Test stale attempts, duplicate completions, cancellation, permit limits, retries, child paths, ordering and checkpoint-before-dispatch in the engine and concurrency suites.

## 2. State and recovery

- [x] 2.1 Separate opaque live execution from the portable checkpoint. Couple split generations with branches and model waits, pending work, requests, batch positions and child lifecycle explicitly. Test that callers cannot deserialize live state directly or dispatch a wait as a task.
- [x] 2.2 Validate each saved role and activation against its compiled owner before dispatch. Test valid round trips and misplaced data for each state kind, including pending continuations, partial joins, batch slots and newly reached or suspended children. Verify failures preserve stored progress.
- [x] 2.3 Port registry, worker, CLI, generated projects and handwritten fixtures. Remove raw completion bypasses. Compile documented Rust examples and verify local restart, graph-free request inspection, distributed takeover, stale-owner fencing and no replay of committed work.

## 3. Integration and independent review

- [x] 3.1 Run the compiler, generated-consumer, lint, local workspace and applicable Rust tooling checks serially. Record commands, results and baseline comparisons. After review fixes and rebase, require the full single-threaded container suite to pass on the integrated change before marking this task complete.
- [x] 3.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep findings blind. The parent checks each finding and disagreement against source and rules, records decisions with reasons, fixes accepted issues and reruns affected checks. Check off only after all four reviews, decisions, fixes and reruns are complete.
