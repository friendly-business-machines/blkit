## ADDED Requirements

### Requirement: Operators can select and verify a standard inference backend
The user guide SHALL cover all five backends, configuration by service, credential scope, supported input types, data disclosure, costs and error routes. Publish separate simulator and optional live results with provider, API, model and verification scope. Demonstrate one unchanged process under two configurations without requiring a live run.

#### Scenario: No provider subscription
- **WHEN** a reader follows the guide without credentials or a local model
- **THEN** the offline example works and the reader can distinguish simulated coverage from live evidence
