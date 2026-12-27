# Design

## Context

Rebase after the published node and standard provider deliveries. They supply the activation reservation, typed decoder, worker registry and simulator harness. The existing `attachment-cloud` feature provides object storage access. The inference principal has different permissions and credential boundaries. A generic bearer service cannot attest to an Azure deployment or sign a Bedrock request.

## Goals / Non-Goals

Add two independent backend registrations with no language or public graph changes. Support one explicit Azure resource and deployment or a regional Bedrock foundation model per service. Exclude resource provisioning, cross-region inference profiles, interactive login, agent services, prompt management ARNs, stored threads, automatic failover and background token discovery.

## Decisions

### Use explicit service identities

Keep `BLKIT_AI_ALLOWED_ORIGINS` and the per-service `BLKIT_AI_<SERVICE>_` prefix. Require the same verified HTTPS policy and bounded single-send transport as the standard provider change. Validate a complete binding before readiness without probing cloud services. Startup errors name fields without values.

| Setting suffix | Azure OpenAI | Amazon Bedrock |
| --- | --- | --- |
| `BACKEND` | `azure_openai` | `bedrock` |
| `ORIGIN` | Exact allowed `https://<resource>.openai.azure.com` | Exact allowed `https://bedrock-runtime.<region>.amazonaws.com` |
| `MODEL` | Azure deployment name | Regional foundation model identifier |
| `AUTH` | `api_key` or `entra_token` | `sigv4` |
| `KEY_FILE` | Dedicated API key or pre-issued access token | Unset |
| `REGION` and `CREDENTIALS_FILE` | Unset | Approved region and a dedicated mounted credential document |

For Azure, restrict the approved deployment to the selected resource. For Bedrock, use an explicit regional model identifier from the operator's allowlist of supported models. Reject ARNs, path separators, routing profiles, conflicting credentials and alternate endpoint sources. Include backend, origin, deployment or model, authentication mode and region in the immutable destination record. Credentials can rotate independently. A new binding is available to fresh activations only.

Use a dedicated mounted AWS credential document containing an access key ID, secret key and optional session token and expiry. Require a complete temporary credential set with expiry for sessions. Use a validated snapshot for one invocation and re-read atomically rotated secrets for subsequent calls. Reject unreadable or expired credentials before sending. Use the same rotation boundary for Azure secrets. No automatic login, metadata endpoint, credential process, ambient profile, attachment identity or token refresh. An operator can supply short-lived credentials using a separate managed secret provisioner. This avoids exposing cloud control-plane permissions to the worker.

### Azure OpenAI

Use the [Azure Responses API](https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/responses) at `/openai/v1/responses`. Set the deployment name in `model`. Send either `api-key` or an Entra bearer token, never both. Reuse the standard Responses body and decoder where supported. Enforce stateless structured output, `store=false`, no tools, no previous response ID and explicit document capability checks. Treat policy blocks as refusal, authorization errors as definite failures and interrupted submissions as uncertain. Keep Azure-specific error parsing and tests independent of public OpenAI.

### Amazon Bedrock

Use [Converse](https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html) at `/model/{modelId}/converse` with bounded content blocks, `inferenceConfig.maxTokens` and [outputConfig.textFormat](https://docs.aws.amazon.com/bedrock/latest/userguide/structured-output.html) for a compatible model. Use safe generated document labels, no external object URLs or provider-managed tools. Reject unsupported combinations before sending. Extract a single answer from `output.message.content`, inspect `stopReason`, handle filtering, length limits and unforeseen tool requests, then map usage through the common validator.

Use a maintained AWS SigV4 library with the explicit credentials and signing region. Sign the final serialized bytes and canonical URI for service `bedrock` immediately before dispatch. Include session tokens correctly. Prefer a small signing dependency over a default SDK client with automatic discovery or retries. Use the existing bounded transport with redirects disabled. Grant [bedrock:InvokeModel](https://docs.aws.amazon.com/bedrock/latest/userguide/security_iam_id-based-policy-examples.html) only for approved regional model resources. Keep credentials outside logs and business state.

### Simulate enterprise boundaries

Reuse the local TLS harness, fixed synthetic identities, deterministic signing time and independently checked AWS request examples. Test encoded model identifiers, header selection, token rotation, invalid expiry and region binding. Use negative sentinels for ambient cloud variables and external requests. Exercise a generated split worker and a combined worker with both storage and inference configured. An invocation must never borrow object storage credentials or an identity belonging to a sibling AI service.

Offer opt-in verification for a single named backend with a pre-provisioned endpoint and bounded synthetic data. No resource creation or configuration changes. Record backend, API, model or deployment alias, date and conclusion without account identifiers or secret values. Disabled or missing access never counts as a pass.

## Risks / Trade-offs

- Credential expiry can interrupt a run. Document rotation before expiry and preserve uncertainty when dispatch has started.
- Cloud support varies by deployment and region. Reject unsupported declarations locally where known and surface sanitized service rejection otherwise.
- Signing dependencies can grow the build. Keep them scoped to inference workers and verify crate, API-only and mock dependency trees.
- Simulations cannot prove tenant permissions, quota, retention or residency. Explicitly distinguish these in the operations guide.

## Migration Plan

Add backend entries to the existing registry and extend the user matrix without changing provider-independent fixtures. Deploy approved settings and narrowly scoped identities before admitting enterprise tasks. Drain affected versions before rollback. Preserve committed results and pending reservations across identity rotation.
