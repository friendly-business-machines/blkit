## ADDED Requirements

### Requirement: Operators can deploy enterprise inference with scoped identities
The site SHALL describe resource and model selection, network boundaries, minimum permissions, credential rotation, supported input modes, common diagnostics and live verification limits for Azure OpenAI and Bedrock. Keep the offline walkthrough independent of cloud accounts.

#### Scenario: Security review
- **WHEN** an operator evaluates either backend
- **THEN** they can identify the data leaving the worker, the destination, required access, the difference between configured and verified support and the steps to disable the integration
