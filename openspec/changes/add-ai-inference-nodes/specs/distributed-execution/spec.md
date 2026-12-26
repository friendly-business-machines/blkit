## ADDED Requirements

### Requirement: Inference honours distributed ownership
Reservation and outcome commits SHALL require a current claim and lease generation. Recovery SHALL respect process retry limits and deadlines. A stale worker SHALL NOT publish output, advance the route, overwrite a winning file or delete any object referenced by committed state. A successor SHALL resume committed progress and resolve a pending reservation without contacting any backend.

#### Scenario: Lease changes during inference
- **WHEN** the original worker submits and loses its lease before the answer commits
- **THEN** an eligible successor handles uncertainty once and the late completion is fenced

#### Scenario: Different backend after restart
- **WHEN** a replacement worker has a different valid service configuration
- **THEN** it cannot replay a previously reserved request against the new backend
