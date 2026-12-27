# Tasks

## 1. Enterprise deployment contract

- [x] 1.1 Rebase onto both published prerequisites. Verify the shared registry, bounded transport and simulator extension points by running the existing standard provider conformance tests and the shared offline examples.
- [x] 1.2 Start with failing worker registry tests and add Azure resource and Bedrock region bindings. Exercise malformed endpoints, cross-provider settings, disallowed models, missing credentials, mixed authentication and explicit configuration overrides. Confirm readiness fails before network access.
- [x] 1.3 Extend durable request identity with cloud-specific fields and protect secret material. Test rotation, changed deployment, changed region and sanitized errors across local restart and PostgreSQL takeover with no second submission.
- [x] 1.4 Document required deployment fields, region constraints and separation from storage identities. Load the sample configuration against synthetic files and confirm inactive roles ignore all inference settings.

## 2. Azure OpenAI

- [x] 2.1 Implement the Azure deployment endpoint and exclusive API-key and Entra token modes. Test both against a local TLS listener with distinct header sentinels, invalid credentials and redirect rejection.
- [x] 2.2 Adapt supported schema and file inputs, final results, usage and content filtering. Test the actual outbound body, deployment selection, refusal, invalid content, interruption and error redaction without contacting Azure.
- [x] 2.3 Add user instructions for least privilege, token rotation, deployment compatibility and cost controls. Check examples against simulator requests and verify no real identifiers or credentials appear in the site.

## 3. Amazon Bedrock

- [x] 3.1 Integrate a maintained AWS signing library behind the worker feature. Verify a fixed synthetic signing example and temporary credential expiry, region, URI encoding and session token handling without cloud metadata or profile access.
- [x] 3.2 Implement bounded Converse requests and responses for supported regional models. Check content blocks, schema, stop reasons, filtering, usage, invalid files, errors and dropped replies with a local simulator. Assert exactly one signed request on ambiguous completion.
- [x] 3.3 Document explicit credential provisioning, regional restrictions, rotation, model compatibility and scoped InvokeModel access. Verify the documented example against synthetic configuration and record the protocol reference.

## 4. Enterprise integration and operator evidence

- [x] 4.1 Exercise Azure and Bedrock in generated combined and split targets and a mixed storage deployment. Test independent credentials, worker-only dependencies and the unchanged business result. Verify no inference SDK enters API-only, mock-only or non-AI applications.
- [x] 4.2 Add both providers to the opt-in live verification command. Simulate single-backend enablement, missing access, unrelated credentials and disabled checks. Prove the normal suite makes no cloud authentication or inference requests.
- [x] 4.3 Publish the enterprise Zensical walkthrough, capability matrix and troubleshooting examples. Execute its offline path and verify that simulated results and optional live evidence are labelled separately.

## 5. Integration and independent review

- [x] 5.1 Run `mise run lint`, `mise run test-local`, `mise run test-generated` and applicable dependency, feature and documentation checks from the development guide. Resolve failures and retain command results, timing reports and peak target usage. Confirm no live AI services, cloud accounts or model downloads were needed.
- [x] 5.2 Obtain four independent read-only reviews of the same completed diff using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to one another's findings. The parent must adjudicate each finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and rerun affected checks. Keep this task unchecked until all four reviews and follow-up work are complete and the review record verifies every disposition. Follow the delivery guide for OpenSpec verification and the full serial container suite before acceptance.
