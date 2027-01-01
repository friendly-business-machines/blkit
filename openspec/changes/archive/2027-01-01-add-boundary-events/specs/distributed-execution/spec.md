## ADDED Requirements

### Requirement: Boundary actions remain fenced across handover

Only a worker with the current unexpired claim and generation SHALL advance boundaries. Persist the earliest eligible wake across graph pauses, child waits and attached timers, including when an instance also has outstanding requests. Retain all individual due instants. Unowned waits SHALL use no task capacity, become eligible on a valid reply or due wake and require the same process identity. Preserve drain, deadline and cancellation rules. Serialize interruption with concurrent API replies and attachment acceptance. Publish existing selective request-change hints only after committed request changes.

#### Scenario: Handover with a nested timer

- **WHEN** a worker releases an instance with an unanswered child request and its boundary timer becomes due while no matching worker is live
- **THEN** a later matching worker can fire the timer once without a reply or retry charge if the enclosing deadline still permits it

#### Scenario: Former owner attempts a second route

- **WHEN** an expired owner tries to commit normal completion after a new owner has committed an interrupting boundary
- **THEN** the database rejects the stale transition and preserves the handler and outstanding request state

#### Scenario: Concurrent reply and interruption

- **WHEN** one replica attempts to accept a typed reply while another attempts to interrupt the same request
- **THEN** only one route wins, no accepted reply is silently overwritten and subscribers see the committed change through the existing API

## MODIFIED Requirements

### Requirement: Distributed input responses retain claim and deadline safety
PostgreSQL SHALL persist requests, portable response type metadata, replies, and matching graph checkpoints so an unowned input-waiting instance remains inspectable and is not claimed until a valid response or a scheduled wake makes work eligible. A worker-owned request/checkpoint transition SHALL be fenced by the current lease and generation. A concurrent response SHALL NOT be lost by a worker's later checkpoint. Acceptance and resumption SHALL be serialized with cancellation, deadlines, boundary interruptions and terminal transitions. Resuming after an input wait SHALL NOT count as an execution failure or consume a retry merely because the worker released its claim. Only workers advertising the same process identity MAY resume it. An instance with parallel runnable work MAY remain claimed while a request is outstanding.

#### Scenario: Lost worker and submitted response
- **WHEN** a worker checkpoints an input request and releases its claim, a client responds, and another capable worker claims the instance
- **THEN** the second worker sees the response and prior committed progress, with no spurious retry or duplicate task result

#### Scenario: Stale owner or competing response
- **WHEN** an old owner tries to checkpoint after losing its lease or two API replicas concurrently submit different replies
- **THEN** the old owner cannot erase a persisted response and at most one client response wins

#### Scenario: No capable worker
- **WHEN** a client answers an input-waiting instance but no worker advertising the exact process identity is available
- **THEN** the response remains durable and the instance waits for a matching worker, subject to its original deadline

#### Scenario: Timed wake with no reply
- **WHEN** an unanswered request has a due timer and a matching worker becomes available
- **THEN** it can claim the instance for the due transition without creating a synthetic reply
