# Distributed execution

## MODIFIED Requirements

### Requirement: Completed work survives worker loss and task errors
A worker's process executor SHALL durably record completed task results and process routing/activation state before dispatching dependent work. Checkpoints SHALL identify completed nodes, typed outputs, selected routes, active branches, and join progress sufficient to resume the same compiled graph. Independent concurrent completions SHALL be serialized so a task already committed before another task's failure is not repeated. In-progress work MAY run again subject to the outbound HTTP replay rules. External effects are not guaranteed exactly once.

#### Scenario: Parallel completion before error
- **WHEN** B and C run concurrently, B's output is checkpointed, and C encounters an execution error
- **THEN** a retry restores B's completion/output and reruns C without rerunning B

#### Scenario: Failure before checkpoint
- **WHEN** a task finishes but its completion was not committed before its worker was lost
- **THEN** a retry may execute that task again only if its replay policy permits it

#### Scenario: Process routing survives takeover
- **WHEN** an OR gateway selected two branches and one completed before owner loss
- **THEN** a new owner restores the selected branches and completed output without reevaluating a different route or waiting for inactive branches

## ADDED Requirements

### Requirement: Outbound requests remain fenced across claims
A worker SHALL confirm its current claim when reserving an outbound attempt and committing an outcome. A new owner SHALL restore the same request identity, attempt budget and next eligible time only when existing process recovery rules allow another attempt. A retryable POST SHALL send the same `Idempotency-Key` and equivalent business request for every attempt of the activation. Separate activations SHALL have distinct identities. Loss of a claim SHALL prevent further dispatch or commits by the former owner once detected.

#### Scenario: Lost reply to a deduplicated POST
- **WHEN** a provider accepts the POST, the worker dies before committing, and both process and HTTP policies allow retry
- **THEN** the replacement uses the original key and request, and only the current owner's validated outcome can advance the process

#### Scenario: Single-attempt POST on takeover
- **WHEN** a new owner restores an unresolved single-attempt POST
- **THEN** it resolves the uncertainty without another send, and a late completion from the old owner cannot advance the process

#### Scenario: Lost worker with no process retry
- **WHEN** the owning worker is lost and the process has exhausted its retries
- **THEN** the instance follows the existing failed-attempt rule, keeps the durable call record for reconciliation and initiates no further HTTP work

#### Scenario: Distinct calls and committed outcomes
- **WHEN** two child calls or distinct visits to the same node produce identical payloads
- **THEN** their keys differ, and a takeover after one outcome commits never sends that completed call again

#### Scenario: Replacement worker uses a different service origin
- **WHEN** a replacement has the matching process identity and an otherwise valid configuration pointing to another origin
- **THEN** it refuses the pending call before transmission, reports a sanitized destination mismatch and preserves the original reservation for reconciliation
