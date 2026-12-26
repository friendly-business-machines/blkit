# Tasks

## 1. Language and validation

- [x] 1.1 Start with failing graph syntax tests for the shipping POST and a GET. Extend token parsing and peer discovery, including multi-file scopes. Verify both examples parse, and invalid properties, methods, paths and service names report source locations.
- [x] 1.2 Resolve service declarations across files and require a fixed path per HTTP peer. Test shared endpoints, duplicate names, an unknown or cross-version reference, conflicting authentication policies, inline URLs, invalid paths and direct credential values. Verify transpilation requires no deployment settings.
- [x] 1.3 Resolve port types and mappings. Add negative tests for missing and duplicate fields, unsupported nested types, non-scalar query inputs, ambiguous bindings and malformed retry or timeout clauses. Verify with `mise run test-fast` and add the peer syntax and wire types to `docs/reference.md`.
- [x] 1.4 Extend route validation and definite availability for success, HTTP failure and uncertainty. Test illegal handlers, null status, stale outputs after a cycle, branch merges and subprocess isolation. Verify the documented shipping source validates and existing subprocess diagnostics still pass.

## 2. Generated graph and typed boundary

- [x] 2.1 Add failing Rust consumer tests, then emit immutable HTTP graph descriptions and activation-bound request builders and completions. Run a targeted generated consumer proving a valid typed handoff, a same-type producer swap rejected by rustc and rejection of unsupervised dispatch before I/O.
- [x] 2.2 Implement the query and JSON codecs. Check exact wire values for Unicode, reserved characters, leading zeros, decimal strings, nulls, nested dictionaries and lists. Verify wrong shapes, missing, extra and duplicate keys and trailing data cannot publish an output. Add an executable example in `examples/` and compile it as direct Rust and as a reusable crate.

## 3. Worker client and configuration

- [x] 3.1 Add a controlled loopback HTTPS fixture with a test CA, request counters and barriers. Introduce the optional async client capability. Verify certificate and hostname rejection, origin checks, no redirects, no ambient proxy or hidden retries, timeouts and streamed limits using the fixture without contacting live providers. Verify changes to dependency and feature selections with the applicable Rust tooling checks.
- [x] 3.2 Resolve per-service base URLs, origin restrictions and token files before readiness with explicit environment file selection and process overrides. Prove a single executable can call two isolated test origins on separate runs. Verify missing, mismatched, anonymous and rotated settings, no fallback and no secret reads in API roles. Check generated source, logs, persisted diagnostics and public errors for credential and payload sentinels. Document setup and rotation in the operator guide.
- [x] 3.3 Implement status, transport and codec outcome classification. Use table-driven tests for representative 2xx, 3xx, 4xx, 5xx, TLS, timeout, interrupted body and size errors. Verify the exact reason, nullable status, retry eligibility and effect certainty for both methods and document the outcome table.

## 4. Durable execution

- [x] 4.1 Add failing engine and store tests, then model the HTTP activation, reserved attempt, delayed retry and resolved outcome. Verify round trips, changed request and policy rejection, malformed ownership, interrupted reservations, transport changes, token rotation, changed origins on local restart and unchanged stored progress on validation failure.
- [x] 4.2 Integrate the scheduler, nested child work and shared permits. Hold a response at a barrier and prove a reservation precedes transmission, independent tasks obey capacity, and persistence failure prevents successor dispatch. Verify cancellation and parent or child deadlines win over late responses.
- [x] 4.3 Implement persisted exponential retry eligibility with checked arithmetic, a stable provider key and a count and time bound. Verify clock boundaries, no permit during backoff, no hidden sends, no budget reset by child or process retry, and separate identities for repeated visits and sibling calls.
- [x] 4.4 Exercise local restart before transmission, after provider acceptance, during backoff and after result commit. Assert exact send counts, identical request bytes and keys where applicable, uncertain handling without a second POST and no replay of committed routes. Document how operators reconcile a possible external effect.
- [x] 4.5 Exercise the same boundaries in the PostgreSQL harness with two workers and forced claim loss. Verify a replacement pointing at another base refuses the pending call without sending, stale reservations and commits fail, a replacement respects the remaining budgets, interrupted work without a process retry stays failed and a deduplicating fixture records one effect across repeated sends.

## 5. Offline development

- [x] 5.1 Start with discovery and package tests. Reserve `*.mock.bl` and `*.test.bl`, keep ordinary nested sources and reject direct fixture compilation. Verify malformed fixtures do not affect production and unique mock data and mock dispatch are absent from production builds.
- [x] 5.2 Implement fixture parsing and typed matching. Verify exact and subset matches, multiple mock files, invalid ports, wrong input types, ambiguous matches, exhausted sequences and intentional raw invalid response bodies. Document the fixture grammar alongside the shipping example.
- [x] 5.3 Build a mock-only transport with per-instance invocation records and isolated sequence positions. Test 503 twice then 200, 422, timeout, delay, connection failure, invalid JSON, retry counts, separate instances and concurrent ambiguity. Compare classification with the live loopback fixture.
- [x] 5.4 Add `blkit run --mock`, usage and shell completions. Launch the shipping application from a remote-target project without live secrets. Prove matched, missing and invalid fixtures never reach a sentinel endpoint or resolve credentials. Verify the local API, resource cleanup and unchanged deployment files. Run the documented interactive example.

## 6. Deployment and user walkthrough

- [x] 6.1 Select the outbound feature only in generated worker roles with HTTP calls. Build and inspect dependencies for direct Rust, crate, local and remote combined, API-only, worker-only and both split packages with and without calls. Verify child-only use enables the client and API roles start without outbound secrets.
- [x] 6.2 Run the shipping example through real generated local and split deployments using the controlled provider. Verify the typed quote, definite rejection, invalid reply and reconciliation paths. Add a linked Zensical walkthrough with setup, wire examples and recovery limits. Check the displayed source and commands, strict site build, rendered links and code blocks.

## 7. Integration and independent review

- [x] 7.1 Run `mise run test-fast`, `mise run test-generated`, `mise run lint`, `mise run test-local` and applicable audit, feature, Rust documentation and public API checks serially. Record results and peak disk use, fix failures and verify the integrated change with the full single-threaded container suite after review and rebase.
- [x] 7.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to each other's findings. The parent must adjudicate every finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and re-verify affected work. Keep this task unchecked until all reviews, decisions, repairs and reruns finish.
