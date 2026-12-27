# Proposal

## Why

Enterprises often route inference through a specific Azure deployment or AWS region. The existing business process should work within those boundaries without embedding cloud credentials, tenant details or vendor payloads in its source.

## What Changes

- Add Azure OpenAI Responses and Amazon Bedrock Converse as worker backends for the same `ai_service` and `ai_task` contract.
- Bind authentication and durable call identity to an approved Azure resource and deployment or Bedrock region and model. Preserve role separation from attachment storage.
- Map supported structured results, documents, usage and exceptional outcomes through the common validation and recovery path.
- Verify both adapters with local protocol simulators and synthetic credentials. Document minimum permissions, optional live checks and verification status.

## Capabilities

### New Capabilities
- `enterprise-ai-providers` covers Azure and AWS deployment selection, authentication, protocol mapping, fail-closed operation and offline verification.

### Modified Capabilities
- `user-documentation` adds an enterprise deployment guide and expands provider coverage reporting.

## Impact

Apply after `add-ai-inference-nodes` and `add-ai-inference-providers` have landed. Rebase onto their shared worker and simulator interfaces. Changes affect inference-enabled workers, optional cloud authentication dependencies, provider tests and operating guidance. No cloud resources, tenant registration, paid keys, GPU or local model are needed for delivery.
