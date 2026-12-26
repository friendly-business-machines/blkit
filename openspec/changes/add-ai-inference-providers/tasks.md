# Tasks

## 1. Configure the five backends

- [ ] 1.1 Rebase onto the published `add-ai-inference-nodes` implementation. Confirm its service, schema, reservation, file and fixture contracts against the invoice example and run that example offline.
- [ ] 1.2 Start with failing registry tests and implement per-service backend, model, origin and secret resolution. Test explicit file overlay, incompatible settings, scope collisions, missing required configuration and no live configuration access from mock or API-only roles.
- [ ] 1.3 Reuse the HTTPS policy in the worker and introduce local protocol simulators with independent expected requests. Test hostname verification, wrong trust roots, origin mismatch, bounded streams, blocked redirects and disabled retries. Re-run existing HTTP boundary tests.
- [ ] 1.4 Document settings, service-specific credential files, data disclosure and startup failures. Validate the examples against the registry with synthetic credentials and check emitted errors for sentinel leaks.

## 2. Implement the individual adapters

- [ ] 2.1 Add OpenAI Responses requests, strict schemas, supported documents and typed answers. Verify completion, refusal, missing usage and incomplete output against the loopback simulator and record the reference and API version with fixtures.
- [ ] 2.2 Add Anthropic Messages with its version and key headers. Test the exact body, inline PDF, stop reasons, text extraction, refusal and usage against independent simulated examples.
- [ ] 2.3 Add Gemini generateContent. Verify safe model routing, header authentication, inline parts, schema, prompt blocking, candidate selection and token counts using the local simulator.
- [ ] 2.4 Add xAI Grok Responses. Verify its documented path, bearer scope, schema, image support, structured answer, error envelope and rejected tool requests against the xAI simulator.
- [ ] 2.5 Add Ollama Chat with bounded non-streaming JSON output. Test explicit loopback policy, model absence, image encoding and finish reasons without installing Ollama or running a model.
- [ ] 2.6 Document supported schema and media combinations, limits and verification status for every adapter. Cross-check each supported entry against a named fixture and each unsupported combination against a zero-send test.

## 3. Verify shared guarantees

- [ ] 3.1 Run a common conformance suite against all five simulators for malformed JSON, incorrect decimal representations, excessive bytes, missing fields, policy blocks, throttling, server errors, dropped connections, cancellation and redaction. Verify exact attempt counts and normalized outcomes.
- [ ] 3.2 Exercise generated workers and service inventory including child graphs. Show the same binary reaches identical typed business results through two simulated providers. Check mock, non-AI, direct crate and API-only dependency isolation.
- [ ] 3.3 Exercise restart, claim loss and changed credentials or backend in the local and distributed harnesses. Assert committed values survive, unresolved work stays uncertain and no hidden retry occurs.

## 4. Publish a reproducible verification path

- [ ] 4.1 Implement separate single-provider live checks with explicit opt-in, one synthetic bounded request and a distinct unverified status. Verify default denial, missing configuration and backend isolation using sentinels and simulators only.
- [ ] 4.2 Add the five-provider Zensical guide and service matrix. Run its offline walkthrough and verify it never implies live verification or requires a model, credentials or account registration.

## 5. Integration and independent review

- [ ] 5.1 Run `mise run lint`, `mise run test-local`, `mise run test-generated` and applicable dependency, feature and documentation checks from the development guide. Resolve failures and retain command results, timing reports and peak target usage. Confirm no live AI services, cloud accounts or model downloads were needed.
- [ ] 5.2 Obtain four independent read-only reviews of the same completed diff using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to one another's findings. The parent must adjudicate each finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and rerun affected checks. Keep this task unchecked until all four reviews and follow-up work are complete and the review record verifies every disposition. Follow the delivery guide for OpenSpec verification and the full serial container suite before acceptance.
