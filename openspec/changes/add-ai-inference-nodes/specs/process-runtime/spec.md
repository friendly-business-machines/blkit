## ADDED Requirements

### Requirement: Inference work is bounded and activation-specific
The executor SHALL use the shared async work budget. Bind completions to the initiating producer, process, child scope and activation. The default timeout SHALL be 60 seconds capped by all applicable deadlines. Enforce finite input, output, attachment and token generation limits. Signal in-flight work on cancellation, timeout or loss of ownership. A committed process control outcome SHALL preclude a subsequent AI outcome.

#### Scenario: Concurrent siblings
- **WHEN** two AI tasks with identical output shapes contend for one permit
- **THEN** at most one runs and a completion cannot be applied to its sibling

#### Scenario: Cancellation
- **WHEN** the process is cancelled while the provider is answering
- **THEN** the worker stops waiting, releases capacity and cannot commit a late result

### Requirement: Recovery cannot cause an implicit second charge
BLKit SHALL durably reserve each inference activation before sending and permit at most one provider submission per activation across retries, restarts and handoffs. Bind the reservation to the logical service, transport, effective destination, model, schema and request identity excluding secrets. A recovered unresolved reservation SHALL resolve as uncertain without resubmission. Reject inconsistent evidence before dispatch. Commit the validated output or diagnostic, generated references, usage and route before releasing successors. Preserve committed results across configuration changes.

#### Scenario: Death after reservation
- **WHEN** the worker crashes after reserving a call and recovery cannot prove its outcome
- **THEN** recovery takes the uncertain path without a second send even if the crash preceded transmission

#### Scenario: New activation
- **WHEN** a bounded cycle legitimately revisits the same task
- **THEN** it has a fresh reservation and cannot reuse an earlier completion
