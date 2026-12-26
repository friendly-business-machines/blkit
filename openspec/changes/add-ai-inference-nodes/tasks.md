# Tasks

## 1. Author and compile a typed AI task

- [ ] 1.1 Add failing language tests for the invoice example, cross-file service resolution, duplicate names, invalid prompts, unsupported settings and missing service declarations. Implement parsing and resolution until `mise run test-fast` passes.
- [ ] 1.2 Check binding types, reply and start file selectors, derived file declarations and success versus exceptional availability. Add failing cases for cross-route reads, child scopes, stale loop values and malformed selectors and verify all fail before Rust emission.
- [ ] 1.3 Generate producer-specific Rust input, result, diagnostic and file reference types and a closed output schema. Compile one generated consumer and a handwritten graph and prove a wrong producer cannot complete the activation.
- [ ] 1.4 Document the new declarations and binding syntax in the language reference. Verify each valid fragment against a compiled example and keep HTTP labels and mappings unchanged in regression tests.

## 2. Worker execution and durable progress

- [ ] 2.1 Implement worker-only service resolution, call preparation and an adapter interface with synthetic test doubles. Verify request capture excludes unrelated fields, credentials, prior state and unbound attachments even under hostile instructions.
- [ ] 2.2 Implement bounded schema decoding, refusal, failures, uncertainty, redacted telemetry and optional usage. Test duplicate keys, nullable fields, nested lists, exact decimals, tool requests, refusal with HTTP 200, truncated bodies, missing counts and over-limit data.
- [ ] 2.3 Add async scheduling, one-send reservations, checked checkpoints and cancellation. Run local recovery tests covering crashes before and after transmission, changed destinations, wrong owners, process retries, child activations and lost commits. Assert exact send counts.
- [ ] 2.4 Fence distributed work and outcome commits. Run container handoff and cancellation tests and repeat the affected cases with `mise run test-stress`. Confirm stale results cannot advance the process or duplicate usage.
- [ ] 2.5 Select worker features and service inventory for every target including nested graphs. Test generated crate, direct Rust, local, combined, split and worker-only builds, readiness failure, API independence and projects with no AI usage. Update the runtime reference and check dependency trees.

## 3. Private input and generated files

- [ ] 3.1 Resolve only selected start and reply attachments with the existing reader. Exercise missing, reordered, consumed, cross-instance, stale activation and oversized files in local and PostgreSQL tests. Assert zero sends on invalid input.
- [ ] 3.2 Render text, Markdown and JSON under private generated object identities. Test exact bytes, type checking, ordered reference restoration and a second node reading the report after restart.
- [ ] 3.3 Scope storage probes to producing workers and persist references with fenced outcomes. Test storage failure, takeover during writes, uncertain commits and orphan handling with local storage and the existing object-store simulator. Prove worker SQL ingress grants remain unchanged.
- [ ] 3.4 Update deployment and backup guidance. Check access examples against simulated read-only and producing workers and assert that logs, checkpoints, public status and SSE expose no private paths or file bytes.

## 4. Offline process authoring

- [ ] 4.1 Extend fixture and case validation for typed AI matchers, contained files, scripted replies, exceptional responses and `expect calls`. Start with failing tests for traversal, ambiguous selection and malformed typed fixtures and verify no case starts on validation errors.
- [ ] 4.2 Connect the mock-only runner to the production decoder and recovery paths. Exercise `blkit test` and `blkit run --mock` with isolated answers, exhausted scripts, unexpected sends, zero-call branches and mixed HTTP and AI peers. Prove no live credential reads or provider connections.
- [ ] 4.3 Publish a runnable invoice project, Zensical navigation and testing guide. Execute the documented examples in the CLI guide harness and verify success, manual review, invalid output and generated file reuse with no AI account.

## 5. Integration and independent review

- [ ] 5.1 Run `mise run lint`, `mise run test-local`, `mise run test-generated` and applicable dependency, feature and documentation checks from the development guide. Resolve failures and retain command results, timing reports and peak target usage. Confirm no live AI services, cloud accounts or model downloads were needed.
- [ ] 5.2 Obtain four independent read-only reviews of the same completed diff using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to one another's findings. The parent must adjudicate each finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and rerun affected checks. Keep this task unchecked until all four reviews and follow-up work are complete and the review record verifies every disposition. Follow the delivery guide for OpenSpec verification and the full serial container suite before acceptance.
