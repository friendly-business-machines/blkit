# Proposal

## Why

A process owner should be able to deploy one typed AI task against different inference APIs without encoding each vendor's authentication, document formats and response envelopes in business logic. The same integration should be testable on a machine with no model or provider account.

## What Changes

- Supply worker adapters for OpenAI Responses, Anthropic Messages, Gemini generateContent, xAI Grok Responses and Ollama Chat.
- Select an explicit backend, model and trusted destination per logical service at deployment. Keep provider details out of `.bl`, API-only roles and mocks.
- Map schemas, supported attachments, refusals, usage and errors onto the shared inference contract. Reject unsupported combinations before exposing data.
- Exercise production adapters with local HTTP protocol simulators. Provide separately invoked, credential-gated live checks and publish an evidence-based support matrix.

## Capabilities

### New Capabilities
- `ai-inference-providers` covers worker configuration, the five wire protocols, transport safety and provider verification.

### Modified Capabilities
- `user-documentation` adds configuration and verification instructions for the five backends.

## Impact

Apply after `add-ai-inference-nodes` has landed and rebase onto its published contracts. Extend the worker's inference feature, deployment configuration, TLS transport helpers, generated application tests and user guides. Existing HTTP policies remain intact. Ollama is an operator-supplied endpoint. Delivery never installs, starts or downloads a model. Azure OpenAI and Amazon Bedrock follow separately.
