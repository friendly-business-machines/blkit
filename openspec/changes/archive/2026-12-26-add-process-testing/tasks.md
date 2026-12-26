# Tasks

## 1. Test files and type checking

- [x] 1.1 Confirm the shared development discovery and mock runner from `add-http-request-node` are integrated before implementation. Start with failing discovery tests for nested, hidden and generated files. Verify sorted test discovery, ordinary source isolation and an unchanged production build containing no fixture sentinel.
- [x] 1.2 Parse scoped `test` declarations with source spans. Document the case grammar and check the approval and shipping samples. Test malformed declarations, duplicate names, absent or multiple outcomes, invalid timeouts and forbidden production declarations in tests.
- [x] 1.3 Resolve the selected process, start inputs, root request peers, HTTP assertions and terminal expectations against the application's existing types. Verify wrong versions, missing and extra fields, nullability, unknown peers, invalid counts and incompatible output shapes fail before building. Run `mise run test-fast`.
- [x] 1.4 Resolve project-contained fixture selections through the shared mock parser. Verify alternate files for identical input, empty selection, relative paths from nested test files, canonical duplicates, missing files and paths outside the project. Document selection and isolation rules.

## 2. Case execution

- [x] 2.1 Build a disposable local runner once per invocation from the same generated Rust. Check pure cases and remote-target projects without live credentials. Verify fresh per-case state, unchanged deployment output and lockfiles, and cleanup on both successful and failed builds.
- [x] 2.2 Drive ordered replies through real request IDs and validation using a test-only peer lookup. Run the approval example and both onboarding reply orders. Check identical prompts, ambiguous or missing requests, early termination, unused replies and unchanged public metadata.
- [x] 2.3 Compare typed results and named terminal outcomes. Verify decimal equivalence, list ordering, record fields, multi-output results, business rejection, cancellation, termination and execution failure. Check a wrong outcome fails at the correct assertion and document the supported forms.
- [x] 2.4 Enforce a finite case deadline, bounded operations and child cleanup. Test a stalled process and a stopped runner, confirm neither can satisfy `expect failed`, and prove the next independent case starts clean.
- [x] 2.5 Connect case-specific mocks and exact invocation counts. Verify 503 twice then 200, a single 422, simulated timeout and zero calls on a skipped branch. Use a sentinel provider to prove missing, ambiguous and exhausted fixtures fail without live traffic. Repeat cases in different orders to verify isolation.

## 3. CLI and guides

- [x] 3.1 Add `blkit test [PROJECT_DIR] [--case NAME]` with help and shell completions. Check the default directory, explicit directory, exact filter, empty project, no match, malformed arguments and a broken unselected case against the CLI binary. Verify help has no build side effects.
- [x] 3.2 Report deterministic case results, failure locations and counts. Capture redirected stdout, stderr and exit status for success, mixed outcomes, compile failure and runner errors. Check for leaked sentinels, raw payloads and unwanted progress frames.
- [x] 3.3 Add a Zensical user walkthrough and reference entries for approval and carrier cases, including a deliberate regression and its correction. Run the displayed files via the public CLI, compare the expected output and exit codes and check the strict site build, links and rendered code.

## 4. Integration and independent review

- [x] 4.1 Run `mise run test-fast`, `mise run test-generated`, `mise run lint`, `mise run test-local` and applicable Rust tooling checks serially. Record results, elapsed time and peak storage. Resolve failures before review and require the full single-threaded container suite to pass on the reviewed, rebased change.
- [x] 4.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to each other's findings. The parent must adjudicate every finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and re-verify affected work. Keep this task unchecked until all reviews, decisions, repairs and reruns finish.
