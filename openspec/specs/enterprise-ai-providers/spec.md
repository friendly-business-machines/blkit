# enterprise-ai-providers Specification

## Purpose

Allow inference-enabled workers to use an approved Azure OpenAI deployment or regional Amazon Bedrock model with an explicit enterprise identity.

## Requirements

### Requirement: Enterprise destinations and identities are bound at deployment
Workers SHALL support `azure_openai` and `bedrock` through the same logical service contract. Bind the chosen backend, resource origin, deployment or regional model, region where applicable and authentication mode to the service before advertising readiness. Require a trusted HTTPS destination and explicit credentials. Never forward an identity to another origin or fall back to a public endpoint, another region, a different model, attachment credentials or an ambient developer login. Credentials SHALL NOT appear in source, output, logs, checkpoint identity or saved fixtures.

#### Scenario: Invalid combination
- **WHEN** a worker is configured for an Azure deployment with AWS settings or a Bedrock origin outside the selected region
- **THEN** it reports the offending setting without disclosing its value or making a request

#### Scenario: Independent role configuration
- **WHEN** the API tier has only its ingress and storage settings and a worker has a separate inference identity
- **THEN** the API tier can serve and only the worker loads the enterprise service configuration

### Requirement: Azure OpenAI uses the specified deployment
The Azure adapter SHALL use the configured Azure resource's Responses API, select the named deployment and support an API key or explicitly supplied Microsoft Entra access token. Require exactly one mode. Map the common schema, supported inputs, final output, token counts and refusal or failure semantics without requesting tools or stored conversation state.

#### Scenario: Deployment name differs from model family
- **WHEN** the operator configures deployment `inference-west`
- **THEN** the request selects `inference-west` on the approved Azure resource and validates the returned typed result

#### Scenario: Expired token
- **WHEN** Azure rejects an access token
- **THEN** the task receives a sanitized authorization failure without switching to an API key or another origin

### Requirement: Bedrock uses regional Converse inference
The Bedrock adapter SHALL authenticate a single non-streaming Converse request for the explicit regional foundation model using AWS Signature Version 4 with dedicated credentials including a session token when applicable. It SHALL map the schema, supported content blocks, response, stop reason and usage to the shared contract. Forbid implicit cross-region routing, model invocation fallback, tool use and automatic SDK retries.

#### Scenario: Temporary credentials
- **WHEN** a worker uses an explicitly mounted temporary credential set
- **THEN** the authenticated request targets only the configured region and model and its answer reaches the shared decoder

#### Scenario: Guardrail stops inference
- **WHEN** Bedrock indicates content filtering or guardrail intervention
- **THEN** the task selects refusal without exposing partial content

#### Scenario: Unknown outcome after send
- **WHEN** a connection drops after submission or ownership changes before commit
- **THEN** recovery never submits a second inference, including after credentials rotate

### Requirement: Enterprise verification has no cloud dependency
Offline tests SHALL exercise real serialization, authentication, response handling, deadlines and isolation against local simulators using synthetic secrets and no ambient credential discovery. Standard checks SHALL never request cloud authentication, account provisioning, inference or local model execution. Live verification SHALL require a separate explicit backend selection and supplied credentials with absent access recorded as unverified.

#### Scenario: Offline build agent
- **WHEN** tests run with no cloud account or with unrelated host credentials
- **THEN** both enterprise simulations execute and no metadata, token or cloud service is contacted

#### Scenario: Limited optional check
- **WHEN** a user explicitly enables a live check for just one configured backend
- **THEN** the check uses bounded synthetic content only on that backend and cannot mark any other integration live-verified
