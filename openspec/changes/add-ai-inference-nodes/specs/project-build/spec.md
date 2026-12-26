## ADDED Requirements

### Requirement: Inference is a worker capability
Generated local, combined and split workers SHALL discover AI services across reachable graphs including children. Require compatible service bindings before readiness or advertisement. A live worker with no supported binding SHALL fail closed. API-only and non-AI targets SHALL need no AI configuration or provider client. Direct and reusable Rust graphs SHALL compile without transport dependencies. Offline execution SHALL exclude live adapters.

#### Scenario: Split application
- **WHEN** a child process invokes an AI task
- **THEN** the worker requires that service and the API package neither loads credentials nor links provider code

#### Scenario: Offline foundation
- **WHEN** an application is built before a live provider is installed
- **THEN** mock execution works and unconfigured live execution cannot claim work
