# Design

## Context

Land `add-ai-inference-nodes` first. This proposal is based on the same initial revision. Rebase it onto the published foundation before implementation and check its actual Rust names and feature boundaries. The current worker in `outbound/live.rs` already validates HTTPS origins, disables redirects and bounds responses. Its `Service` supports anonymous or bearer requests and its one MiB payload and HTTP decoding rules are specific to `http_request`.

## Goals / Non-Goals

Use a single logical service across deployments with no provider syntax in a process. Send exactly one stateless inference request when eligible. Exclude coding CLI wrappers, arbitrary OpenAI-compatible servers, agent loops, hosted file uploads, conversational memory, streaming and model downloads. Offline validation establishes behaviour against the documented protocol. It cannot establish model quality, account eligibility or current live service behaviour.

## Decisions

### Select a trusted destination per service

Load the existing explicit environment overlay into a worker-only immutable registry keyed by logical name. Use independent settings from HTTP. A representative configuration for an operator with an approved model looks like this.

```sh
BLKIT_AI_ALLOWED_ORIGINS=https://api.openai.com
BLKIT_AI_INVOICE_INTELLIGENCE_BACKEND=openai
BLKIT_AI_INVOICE_INTELLIGENCE_ORIGIN=https://api.openai.com
BLKIT_AI_INVOICE_INTELLIGENCE_MODEL=<approved-model-id>
BLKIT_AI_INVOICE_INTELLIGENCE_KEY_FILE=/run/secrets/invoice-openai
```

Replace the placeholder with a deployment value. Use comma-separated exact origins. For the public APIs require the backend's canonical provider host as well as operator approval. Bind each key only to its service and origin. Require model identifiers safe for the provider field or one encoded path segment. Reject unknown settings for an active binding, empty overrides, unsupported credentials and malformed URLs before readiness. Never probe an endpoint for model discovery at startup. Supply a documented compatibility table per protocol and validate known capabilities before dispatch. Providers can still reject a selected model at runtime. Configuration changes take effect on worker restart. Preserve the foundation's immutable activation identity and keep prior unresolved work fenced.

Allow Ollama only at an approved HTTPS origin or explicit literal loopback HTTP endpoint with no credentials. Treat it as an external operator-managed service. Never pull models, search localhost, run a daemon or send a secret to a plain HTTP endpoint. Deployment controls whether bound data may leave its trust domain.

### Adapt the wire format in the worker

Keep an adapter per protocol with shared typed request preparation and completion handling. Factor the reusable HTTPS policy out of `outbound/live.rs` without broadening generic HTTP authentication, size or retry policies. Share one bounded dispatch path with certificate verification, no redirects, cookies, ambient proxies or hidden retries. A generic HTTP template would allow untrusted mappings to alter authentication, tools or destination. A full SDK per provider would duplicate transport policy and increase generated binaries.

| Backend | Request and authentication | Result contract |
| --- | --- | --- |
| `openai` | [Responses](https://platform.openai.com/docs/guides/structured-outputs) at `api.openai.com/v1/responses` with bearer token, `text.format` JSON schema and `store=false` | Check completion status, extract one final output text or explicit refusal, read usage |
| `anthropic` | [Messages](https://platform.claude.com/docs/en/api/messages/create) at `api.anthropic.com/v1/messages` with `x-api-key`, pinned API version and [output_config.format](https://platform.claude.com/docs/en/build-with-claude/structured-outputs) | Check stop reason, one answer text block and usage |
| `gemini` | [generateContent](https://ai.google.dev/api/generate-content) at `generativelanguage.googleapis.com/v1beta/models/{model}:generateContent` with `x-goog-api-key`, JSON MIME type and response JSON schema | Check prompt blocking and finish reason, one final candidate and usage metadata |
| `xai` | [Grok Responses](https://docs.x.ai/developers/rest-api-reference/inference/responses) with bearer token, [structured text format](https://docs.x.ai/developers/model-capabilities/text/structured-outputs) and disabled storage | Check the xAI envelope and finish status independently of OpenAI |
| `ollama` | [Chat](https://docs.ollama.com/api/chat) at `/api/chat` with `stream=false` and JSON Schema in `format` | Require final `done`, check finish reason and message content, map prompt and evaluation counts |

Record the selected official API versions, origins and schema subsets with synthetic fixtures. For xAI use the documented Grok Responses origin `https://api.grok.com`, with no automatic origin substitution. Verify protocol examples against the published references at implementation. Keep each adapter's native schema translation lossless for the supported subset. Reject unsupported structural requirements. The inner decoder independently checks exact values and duplicate keys. Discard separately identified reasoning metadata without logging it. Never accept multiple final answers or tool calls.

All adapters support bound UTF-8 data. Map inline PDFs for supported [OpenAI](https://platform.openai.com/docs/guides/pdf-files), [Anthropic](https://platform.claude.com/docs/en/build-with-claude/pdf-support) and [Gemini](https://ai.google.dev/gemini-api/docs/document-processing) models. Use supported inline images including [Ollama vision](https://docs.ollama.com/capabilities/vision) and [Grok vision](https://docs.x.ai/developers/model-capabilities/images/understanding). Require the combination of modality and structured output. Validate bytes and encoded limits before submission. No remote URLs, unbound filenames, OCR fallback or document conversion.

Use explicit refusal or safety blocking for `ai_refusal`. Classify invalid schemas, malformed completed responses, truncation, authentication errors and explicit rate limits as `ai_failure`. Loss after possible submission including an ambiguous server error is `ai_uncertain`. Keep usage optional. Never retry to repair JSON.

### Test actual HTTP boundaries

Extend `crates/blkit-core/tests/fixtures/https.rs` and generated project tests patterned on `tests/support/outbound_http.rs`. Route production serializers through a test-only local connection and trust setup while preserving intended host and TLS verification. No production endpoint override for simulators. Assert the full request, body shape, permitted data, credential header and send count against independently authored examples. Test hostile responses and cancellation in addition to fixture successes. A mock-only transport alone cannot catch wire errors.

Keep live checks in a separate opt-in command outside normal discovery. Require explicit selection of exactly one backend, supplied verification configuration and affirmative live opt-in. Limit to one short synthetic prompt with a small token ceiling. Never log content or credentials. Report unavailable, failed and verified distinctly. No automatic retries or scheduled checks.

## Risks / Trade-offs

- Schema support varies by model. Document tested combinations and fail closed on unsupported structure.
- A provider may retain submitted data under its own policies. Minimise the payload, disable optional storage and explain the disclosure boundary.
- Simulators drift. Keep sources and API revisions near fixtures and expose optional verification details in the user matrix.

## Migration Plan

Add adapters behind the worker inference feature. Keep the mock registry isolated. Exercise the invoice workflow on two different simulated backends with the same binary. Deploy service settings before enabling a version that uses live inference. Drain that version before rollback. Keep the original credentials outside the checkpoint and never reroute an unresolved submission.
