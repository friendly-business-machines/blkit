# Tasks

## 1. Declare and validate attached events

- [x] 1.1 Start with failing language tests for all three peer declarations, `boundary_end` and qualified sources in `flow <activity>.<event> -> <target>;`. Extend parsing, diagnostics and project merge. Verify single-file and cross-file resolution, same-name events on distinct hosts, malformed pairs and legacy syntax with `just test-fast`.
- [x] 1.2 Add failing graph validation cases and implement per-process event selection, valid hosts, modes, durations, filter ordering and conflicting outcome checks. Verify wrong hosts, unqualified sources, invalid properties and unchanged HTTP, AI and subprocess examples with `just test-fast`.
- [x] 1.3 Add failing semantic cases and check typed event expressions, parallel observation scope, definite bindings, cycle bounds, replacement joins and closed side branches. Verify rejected stale, future and cross-scope values, valid nullable inputs and correct branch termination with the graph validation suite.
- [x] 1.4 Document declaration syntax, supported hosts, qualified flows and compatibility rules in the reference. Parse every new example with the transpiler tests.

## 2. Generate typed event metadata and durable activation state

- [x] 2.1 Start with failing generated-consumer tests. Emit per-process event metadata, typed dependency and filter evaluators and handler targets, retaining Rust graph construction compatibility. Run targeted `just test-generated` cases including compile failures for wrong value types and service discovery on event paths.
- [x] 2.2 Add checkpoint round-trip and corruption tests first. Implement versioned subscription state, split and child identity, branch ownership, firing counts, retained observations, due times and pending results. Verify old graphs restore and inconsistent snapshots fail before dispatch in core recovery tests.
- [x] 2.3 Implement activation entry and close including task loops, empty and interrupted batches, nested child calls and repeated split generations. Drive direct Rust graphs with controlled time and verify that stale work cannot commit. Document direct stepping and wake behavior with a compiled example.

## 3. Execute and arbitrate boundary paths

- [x] 3.1 Write failing branch lifecycle tests. Implement scoped interruption, cancellation signalling, replacement join accounting and independent side branches under the shared task limit. Verify pending normal results, multiple firings, scoped termination and recovery at each branch end.
- [x] 3.2 Drive conditions at entry and on typed producer changes. Test interruption before dispatch, during a pending request and during an in-flight call. Cover unselected OR siblings, missing versus null, false-to-true rearming and restart without duplicate dispatch. Run a generated example and verify that a concurrent producer triggers the condition before the join.
- [x] 3.3 Integrate one-shot timers with the scheduler, nested wake selection and pending tasks. Test both modes, busy permits, pause interruption, equal due times, simultaneous condition changes and enclosing deadlines using controlled time. Document and run a non-interrupting timer example that verifies the host remains active.
- [x] 3.4 Implement filtered and catch-all error dispatch for HTTP, AI and child errors. Exercise ordering, diagnostics, unmatched outcomes, child cancellation, retries and existing `on` routes in failing-then-passing offline fixtures. Document and run a filtered failure using `blkit test`.
- [x] 3.5 Test interruption during a live simulated call and recovery from saved outbound reservations. Preserve HTTP retry budgets, AI single submission, generated file ownership and late completion rejection. Assert exact call counts and attachment state across simulated failures and restarts.

## 4. Persist waits, replies and interrupted work

- [x] 4.1 Add local store race tests first. Serialize boundary commits with reply acceptance, cancellation and expiry in Turso. Verify either input or a scheduled wake resumes an idle instance, including after restart, with correct request IDs and no extra attempts.
- [x] 4.2 Extend the PostgreSQL harness with failing nested timer, claim loss and takeover scenarios. Implement fenced updates, due wake eligibility and request reconciliation. Verify drain, rollback, expiry without workers and stale owner rejection with targeted container tests.
- [x] 4.3 Exercise both orderings of JSON and multipart replies racing interruption. Verify API snapshots, late response rejection, attachment cleanup and selective post-commit SSE notifications in local and remote tests. Repeat critical concurrency cases using `just test-stress`.
- [x] 4.4 Update the user guide with the runnable examples, request lifetime, operational effects and checkpoint rollout and rollback. Verify documented commands, example fixtures and user documentation checks with no live services.

## 5. Integration and independent review

- [x] 5.1 Run `openspec validate add-boundary-events --strict`, `just lint`, `just test-local`, `just test-generated` and applicable Rust tooling checks. Record the results and resolve failures before review. Track subsequent integrated full verification through the repository delivery procedure.
- [x] 5.2 Obtain four independent read-only reviews of the same completed diff using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to each other's findings. The parent must adjudicate every finding and disagreement against code and sources, record decisions and reasons, implement accepted fixes and re-verify affected work. Keep this task unchecked until all four reviews, adjudication, fixes and affected checks are complete with recorded evidence.
