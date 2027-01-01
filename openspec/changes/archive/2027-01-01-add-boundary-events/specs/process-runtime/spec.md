## ADDED Requirements

### Requirement: Event choices are durable and exclusive

Direct and worker execution SHALL use the same trigger and routing semantics. Persist event state and activation identity with the graph, including child and split visits, observation progress, due instants, event branches and results pending branch completion. Commit the winning transition, its invalidated work, request changes and new routes atomically before successor dispatch. Preserve existing HTTP and AI reservations, committed outcomes, generated file ownership and retry limits. A boundary SHALL neither resubmit an unresolved call nor imply rollback of an external effect. Reject incompatible or inconsistent saved state before dispatch. Graphs without events SHALL retain existing checkpoint compatibility.

#### Scenario: Restore after interruption

- **WHEN** a timer interrupted an AI call after submission and the worker stopped after committing the handler
- **THEN** recovery resumes that handler with no second submission and a late answer cannot expose an output or replace the selected route

#### Scenario: Damaged state

- **WHEN** a saved subscription names a different activation, invalid attachment, incompatible typed value or duplicate firing
- **THEN** restore rejects it before executing any handler or sending any call

### Requirement: Competing activity transitions have a single winner

External cancellation, enclosing deadline expiry and ownership fencing SHALL retain priority. A durable completion or accepted reply for the attached request SHALL exclude a later interruption of that activity. A committed interruption SHALL invalidate the request and all pending descendant requests, omit them from outstanding requests, reject late responses without storing new attachments and emit the usual change notifications. Other requests SHALL remain answerable. Serialize contenders by durable transition order. For a still-open host, evaluate eligible timers in due-time order with ties broken by qualified flow order. Then evaluate newly satisfied conditions in qualified flow order before processing any still-pending normal or error completion. Stop evaluating a host once closed. Commit any earlier non-interrupting firings in that transition as well. An already accepted reply in an interrupted descendant SHALL remain durable without reviving that scope.

#### Scenario: Interruption commits first

- **WHEN** an interrupting event commits before a client submits a reply to the affected request
- **THEN** the API rejects the reply, the interrupted ID disappears from the request list and the handler runs once

#### Scenario: Reply already accepted

- **WHEN** a reply commits before an interrupting timer becomes due but the worker has yet to consume it
- **THEN** processing the reply takes precedence for that request and the timer cannot interrupt it

#### Scenario: Equal due times

- **WHEN** two interrupting timers on one activity become due together
- **THEN** the first qualified flow in that process wins and later recovery makes the same choice

## MODIFIED Requirements

### Requirement: Input requests pause graph activations durably
On reaching an input-request task node, the runtime SHALL checkpoint a distinct request identity, prompt, response-port names and types, and its graph activation before exposing the request to clients. Each response SHALL advance only its corresponding activation from the saved graph checkpoint, preserving its existing state. Other ready or in-flight branches MAY continue. When no work can run until additional input arrives, the instance SHALL report `waiting-for-input`, retain its outstanding requests without a clock wake, and release worker capacity. If input and a scheduled boundary are both pending and no work is runnable, it SHALL release capacity, preserve outstanding requests and expose the earliest pending wake instant in the waiting state. Either a valid reply or the wake SHALL make it eligible. Requests in child processes SHALL retain the parent instance ID and independently scoped activations. On restart, the runtime SHALL restore the saved graph state, outstanding requests, and accepted responses without creating duplicate requests.

#### Scenario: Await and resume
- **WHEN** execution reaches a request with no other runnable work or scheduled wake and the client subsequently supplies a valid response
- **THEN** status reports `waiting-for-input` with the request, the worker is not occupied during the wait, and a worker resumes the same instance using the committed response

#### Scenario: Two outstanding activations
- **WHEN** parallel branches or repeated visits reach two input requests, including requests in child processes
- **THEN** each has a different request ID, either may be answered first, and its response cannot satisfy the other

#### Scenario: Other branches keep running
- **WHEN** a request is reached while an independent task is still running
- **THEN** the request becomes visible without cancelling that task; a response received before the task finishes remains available for the graph's next safe advancement

#### Scenario: Restart while awaiting input
- **WHEN** a local server or distributed worker stops and restarts after a request was persisted
- **THEN** the same instance and request IDs remain inspectable, and a later response continues the instance from its persisted checkpoint

#### Scenario: Waiting for a timer and a reply

- **WHEN** an input request with a pending non-interrupting timer is the only active work
- **THEN** the worker releases capacity, exposes the request and wake instant, and returns to input-only waiting after the timer branch finishes if the request is still open and no other work or timer remains

### Requirement: Terminal events and execution failures have distinct outcomes
When a top-level compiled graph reaches a normal `end`, the instance SHALL complete with its typed output. Reaching a named `error` SHALL produce a business-error terminal outcome with the node's name, distinct from execution failure. Reaching `cancel` SHALL produce a cancelled outcome and `terminate` SHALL produce a terminated outcome. `error`, `cancel`, and `terminate` SHALL stop graph advancement, signal in-flight sibling work in their scope, and SHALL NOT consume or schedule execution retries. A child graph's terminal SHALL first be offered to its parent's matching subprocess handler. Without one it propagates to the parent. An `end` SHALL complete only when the graph's active work has satisfied its required joins and finished all outstanding non-interrupting branches in that scope. A branch end SHALL retire only its own firing. The runtime SHALL preserve a pending normal result until the last such branch completes. External cancellation SHALL continue to result in cancelled status.

#### Scenario: Named business error
- **WHEN** routing reaches a named `error` node while another branch is active
- **THEN** work in that process scope stops, its in-flight siblings receive cancellation requests, and the outcome is not retried

#### Scenario: Termination halts parallel work
- **WHEN** a top-level graph reaches a `terminate` node while a sibling task is in flight
- **THEN** no successor starts, the sibling receives a cancellation request, and the instance becomes terminated

#### Scenario: Normal end needs joined work
- **WHEN** a branch finishes but another activated branch required by its join is still running
- **THEN** the instance does not complete until the join and typed `end` are reached

#### Scenario: Caught child terminal does not end parent
- **WHEN** a child reaches `terminate` and its parent has an `on terminate` link
- **THEN** the child scope stops, the parent's handler route continues, and unrelated parent sibling work is not cancelled

#### Scenario: Pending normal completion
- **WHEN** the main route reaches a normal end while an additional branch still awaits input
- **THEN** the instance preserves the pending result across restart and publishes it once when that branch finishes
