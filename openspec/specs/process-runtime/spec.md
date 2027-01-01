# process-runtime Specification

## Purpose

Defines the single-node execution and control contract for versioned, compiled business processes, including durable instance state, graph task scheduling, cancellation, and a development REST API.

## Requirements

### Requirement: Registered processes have stable identities
The runtime SHALL register compiler-emitted `.bl` process graphs by namespace, version, and name, and SHALL reject duplicate identities. It SHALL consume the compiled graph rather than construct the process map from separately registered tasks. A local start request SHALL identify exactly one registered process and provide a JSON object whose keys correspond exactly to the process start event's declared output ports and whose values satisfy their declared types; a one-port start event SHALL still require an object. A distributed API SHALL instead accept syntactically valid JSON only after finding a recent, non-draining worker advertising the exact namespace, version, and process identity in PostgreSQL. It SHALL queue the input without linking executable process definitions or performing typed port validation; a worker claiming that instance SHALL validate the input and initialize its compiled-graph checkpoint before dispatching any tasks.

#### Scenario: Start a registered process
- **WHEN** a client starts `orders` version `1.0` process `approve` with valid input such as `{"amount": 3}` for a start event with `output amount: Number;`
- **THEN** the runtime creates a new instance with a unique ID associated with that exact process identity

#### Scenario: Unknown process or invalid input
- **WHEN** a client names an unregistered identity, supplies a scalar instead of an object, omits/adds a port key, or supplies a value incompatible with the port type to a local server
- **THEN** no instance starts and the client receives an actionable error

#### Scenario: No capable distributed worker
- **WHEN** a client starts an identity for which PostgreSQL has no non-draining worker with a sufficiently recent heartbeat advertising that exact identity
- **THEN** the distributed API reports unavailability and creates no instance

#### Scenario: Invalid input admitted to a distributed worker
- **WHEN** a live matching worker was advertised at admission but the client supplies a well-formed JSON value incompatible with the process start ports
- **THEN** the distributed API returns an instance ID and the claiming worker records a terminal failed instance with an actionable input error, without dispatching process tasks or retrying invalid input

#### Scenario: Worker vanishes after admission
- **WHEN** an advertised worker stops after the distributed API accepts a request
- **THEN** the instance remains queued and inspectable for a future worker advertising the same identity; admission does not guarantee immediate execution

### Requirement: Each instance has a persisted lifecycle
The runtime SHALL persist an instance's identity, process identity, input, status, current owner when applicable, committed graph checkpoint, retry/attempt metadata, and available terminal result or failure. Status SHALL distinguish pending, running, retry-waiting, cancelling, completed, business-error, failed, cancelled, and terminated instances. A status lookup SHALL return the recorded state, named business-error node when applicable, and terminal outcome when one exists. A failed attempt while retry remains SHALL NOT be reported as a terminally failed instance.

#### Scenario: Observe a completed process
- **WHEN** a registered compiled process finishes successfully
- **THEN** its status is completed and its typed output is available to the client

#### Scenario: Inspect after restart
- **WHEN** the server is restarted with its existing state store
- **THEN** previously recorded instance identities, inputs, checkpoints, retry state, statuses, and terminal outcomes remain available

#### Scenario: Interrupted execution at restart
- **WHEN** the local server restarts after stopping while an instance was pending, running, or cancelling
- **THEN** pending work remains queued, a running attempt is recorded as interrupted and resumes from its checkpoint only if retries permit, and accepted cancellation cannot turn into a successful completion

#### Scenario: Retryable attempt is visible
- **WHEN** an execution error occurs with retries remaining
- **THEN** status distinguishes the waiting instance from a terminal failure and retains the last attempt's failure reason

### Requirement: Ready tasks execute with bounded concurrency
The runtime SHALL execute the compiler-emitted explicit graph by advancing named `.bl` decision-task nodes only when all typed inputs bound on the activated route and all upstream control-flow dependencies are available. It SHALL evaluate compiled AND, OR, and XOR routes using start-event values and committed task outputs, propagate only activated branches, and allow independent ready tasks, including tasks from separate instances, to run concurrently subject to a configurable in-flight task limit. A completed task's output and the process's routing progress SHALL be committed as a process-state checkpoint before successor dispatch. A completed instance reaching a typed normal end event SHALL expose its bound result: the direct value for one input port, or a JSON object keyed by input-port name for multiple ports.

#### Scenario: Independent tasks run together
- **WHEN** two independent decision tasks become ready and capacity is available
- **THEN** both can execute without waiting for the other to finish

#### Scenario: Dependencies and capacity gate dispatch
- **WHEN** a task has an unfinished activated flow prerequisite, an unavailable required binding, or the shared in-flight limit is reached
- **THEN** it waits without exceeding the limit and runs only if its instance is still active when ready

#### Scenario: Conditional routes and joins
- **WHEN** an XOR gateway selects one branch or an OR gateway selects several branches
- **THEN** only selected branches run, and their corresponding join waits for the activated incoming branches before advancing

#### Scenario: Task failure
- **WHEN** a decision task reports an execution error
- **THEN** no successors are dispatched, in-flight siblings receive cancellation requests, and the attempt either waits for a policy-permitted checkpointed retry or becomes terminally failed

#### Scenario: Committed sibling output
- **WHEN** one parallel task's result commits before another task fails
- **THEN** the first task's output remains in the checkpoint and that task is not rerun on retry

#### Scenario: Multi-port normal result
- **WHEN** an end event has `input total: Number;` and `input label: String;` and both are bound on the activated route
- **THEN** the completed result is a JSON object with `total` and `label` keys and their bound values

#### Scenario: One-port normal result
- **WHEN** an end event has only `input total: Number;` and receives `3`
- **THEN** the completed result is the JSON number `3`, not an object

### Requirement: Cancellation halts graph advancement and signals running tasks
The runtime SHALL accept a cancellation request for a pending, running, or cancelling instance. On acceptance it SHALL persist the cancellation state before any further task dispatch or gateway advancement, prevent further graph token advancement, and invoke cancellation on all `.bl` task nodes already in flight. Task completions received after acceptance SHALL NOT dispatch successors or turn the instance into completed. Cancellation is cooperative and does not guarantee rollback of work already performed by a task.

#### Scenario: Cancel before dispatch
- **WHEN** a pending instance is cancelled
- **THEN** it becomes cancelled and none of its tasks start

#### Scenario: Cancel during parallel tasks
- **WHEN** an instance with two in-flight tasks is cancelled
- **THEN** both receive cancellation calls, no further tasks are dispatched, and the instance resolves to cancelled

#### Scenario: Completion races with cancellation
- **WHEN** a task completes as a cancellation request is accepted
- **THEN** serialized state ordering decides which event is first; after cancellation wins, that completion cannot advance a token or overwrite cancelled status

#### Scenario: Repeated or terminal cancellation
- **WHEN** cancellation is repeated for an already cancelling/cancelled instance, or requested for an already completed/failed instance
- **THEN** repeated cancellation is safe and terminal completion/failure is not overwritten

### Requirement: Development server exposes process control over REST
The single-node development binary and distributed REST service SHALL provide JSON endpoints to start a process, inspect an instance, and request cancellation. The local server SHALL distinguish successful acceptance, invalid input, unknown identities, conflicting terminal states, waiting retries, completed results, modeled business errors, and execution failures with appropriate HTTP responses and status fields. The distributed API SHALL reject malformed JSON before creating an instance, report absence of a live capable worker as unavailable without creating an instance, and report typed input failures through the accepted instance's persisted status after worker validation. Both binaries SHALL bind locally by default; distributed remote access SHALL require an operator-managed authenticated ingress.

#### Scenario: Start and inspect via HTTP
- **WHEN** a client POSTs valid input to `/processes/{namespace}/{version}/{name}/instances` and then GETs `/instances/{id}`
- **THEN** the start response identifies the instance and the GET response reports its persisted state and result when completed

#### Scenario: Cancel via HTTP
- **WHEN** a client POSTs to `/instances/{id}/cancel` while it is active, queued, or waiting for retry
- **THEN** the response acknowledges cancellation, advances no more work, and subsequent GETs report cancelling or cancelled status

#### Scenario: Invalid and missing requests
- **WHEN** the client POSTs malformed JSON, the local server receives a typed-invalid start input, or an instance ID does not exist
- **THEN** the API returns a client error without starting or modifying an instance

#### Scenario: Distributed typed-input error
- **WHEN** a distributed API accepts syntactically valid JSON for an advertised process but the worker finds its start ports or types invalid
- **THEN** the API has returned an instance ID and subsequent GETs show a failed instance with the validation reason

#### Scenario: Distinct business and execution errors
- **WHEN** one instance reaches a named business-error node and another exhausts execution retries
- **THEN** status reports the first as a business error with its node name and the second as failed with an execution reason

### Requirement: A local worker polls durable pending work in the API process
A local API+worker binary SHALL validate process identity and typed input before admitting an instance, persist it as pending work, and run an in-process worker that polls and claims eligible persisted instances rather than starting execution directly from the HTTP request. The worker SHALL enforce the configured in-flight task concurrency limit, checkpoint progress before dependent work, honor cancellation, retries, waits, and deadlines, and recover pending or interrupted work according to existing local recovery rules after restart. It SHALL use the local store without a separate worker executable or PostgreSQL.

#### Scenario: Request queues work locally
- **WHEN** a client starts a valid process through a local API+worker binary
- **THEN** the request returns an instance ID after durable admission and an in-process worker claims and executes it asynchronously within the concurrency limit

#### Scenario: Local validation remains immediate
- **WHEN** a local API receives a process identity or typed input that is invalid
- **THEN** it returns an actionable error without creating an instance or queue entry

#### Scenario: Local worker restarts
- **WHEN** the local API+worker process stops with pending or in-progress work and is restarted against the same local store
- **THEN** pending work remains claimable and in-progress work resumes only according to existing checkpoint and retry rules without replaying completed tasks

#### Scenario: Cancel before claim
- **WHEN** a locally queued instance is cancelled before its worker claims it
- **THEN** no task starts and the instance remains cancelled

### Requirement: Local development honors source-defined recovery
The local single-node development server SHALL execute the same compiled named graph, terminal nodes, checkpoints, and source-declared retry policy as distributed mode. It SHALL persist enough process state to resume from the last committed checkpoint after a restart, counting interrupted work as an execution failure; it SHALL NOT replay completed tasks. The local store SHALL NOT require PostgreSQL.

#### Scenario: Dev-server restart with retry
- **WHEN** the local server stops while a task is in progress after an earlier task was checkpointed and retry limits permit
- **THEN** restart retains the earlier task's output and schedules only unfinished work after the configured delay

#### Scenario: Dev-server restart without retry
- **WHEN** the local server restarts while an instance was running and its policy permits no retry
- **THEN** the instance is marked terminally failed with an interruption reason and its committed checkpoint remains inspectable

### Requirement: Subprocess calls execute durably within one instance
The runtime SHALL execute a subprocess as a child graph within its parent's instance ID, without creating or exposing a separate child instance. It SHALL checkpoint child progress, selected routes, completed outputs, waits, retry state, and deadline origin with the parent state before dispatching dependent work. Repeated or concurrent activations of one subprocess node SHALL have independent child state. Local and distributed execution SHALL resume unfinished child work from that checkpoint without replaying committed results; in-flight/uncommitted external effects MAY repeat as with ordinary tasks. Child work SHALL share the parent instance's in-flight task limit and SHALL release worker capacity while waiting.

#### Scenario: Resume after child wait
- **WHEN** a child checkpoints completed work and a pending wait, then the worker or local server restarts
- **THEN** the parent keeps its instance identity, resumes the wait at its original wake instant, and does not replay committed child work

#### Scenario: Concurrent child activations
- **WHEN** two branches call the same child process concurrently
- **THEN** each call retains its own progress and output, under the shared in-flight task limit

### Requirement: Subprocess policies and outcomes are scoped
A child SHALL retain its own retry and deadline policies while executing in the parent instance. Its retry window and deadline origins SHALL be persisted from entry into the subprocess node (`queued`) or first execution of that child activation (`first_claimed`), not from the parent's start; they SHALL NOT reset across worker handoffs, waits, or child retries. A child's deadline expiry SHALL yield its `timeout` error outcome without retry, and a child's modeled `error`, `cancel`, or `terminate` SHALL stop its child scope and signal in-flight child work. A matching parent handler SHALL advance its configured exceptional route; an unhandled outcome SHALL end the whole parent instance with the same outcome and terminal name where applicable, stopping sibling work. Child execution failures SHALL use the child's retry policy first; once exhausted, they SHALL fail the parent attempt under its retry policy. Parent-initiated cancellation and parent deadline expiry SHALL stop all active children regardless of handlers and take precedence over later child completions.

#### Scenario: Child error is handled
- **WHEN** a child reaches a named `error` with a matching `on error` handler
- **THEN** the child stops, the parent follows the handler route, and the parent is not reported as a business-error instance

#### Scenario: Child deadline is catchable
- **WHEN** a child deadline expires before its parent deadline and the parent has an `on error` route
- **THEN** the child stops with `timeout` and the parent follows the error handler without resetting the parent's deadline

#### Scenario: Child execution retry is exhausted
- **WHEN** a child task fails and exhausts the child's configured retries
- **THEN** the parent attempt fails and follows its own retry policy, preserving committed child work

#### Scenario: External cancellation overrides handler
- **WHEN** cancellation of the parent is accepted while a child is running
- **THEN** child work receives cancellation signals, no child handler route runs, and the parent resolves to cancelled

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

### Requirement: Intermediate waits resume durably without worker occupation
On reaching a `pause for` node, the runtime SHALL checkpoint a single wake instant computed from entry time plus its declared duration. On reaching a `pause until` node, it SHALL evaluate the typed timestamp once, checkpoint that instant, and treat an instant in the past as immediately eligible. The instance SHALL expose a waiting state and wake time, release any worker claim while waiting, and resume the same activation at or after eligibility without external input. After restart or retry, a checkpointed wait SHALL NOT be reevaluated or extended. Cancellation SHALL remain available while waiting.

#### Scenario: Delay survives restart
- **WHEN** an instance checkpoints a ten-minute pause and its server restarts five minutes later
- **THEN** it remains waiting for the original wake instant and continues only when that instant arrives

#### Scenario: Past timestamp
- **WHEN** `pause until` evaluates to an instant earlier than entry time
- **THEN** the instance continues without an unnecessary wait

### Requirement: Each repeated graph activation is independently checkpointed
The runtime SHALL distinguish repeated activations of the same node, concurrent multi-instance invocations, and gateway-join generations so a committed earlier visit does not suppress a later one. Task-loop bounds SHALL stop further iterations at the first exceeded limit with a `task-iteration-limit` business-error outcome; a sequential or parallel multi-instance task SHALL return results in input order and an empty input list SHALL return an empty result list. A process deadline SHALL take precedence over new work; retries SHALL resume only unfinished invocations, and cancellation SHALL stop all outstanding invocations. Parallel invocations SHALL respect the shared in-flight task limit.

#### Scenario: Back-edge visits task twice
- **WHEN** a route visits the same task twice and the first result is committed
- **THEN** the second activation runs and stores its own result without replacing or replaying the first activation

#### Scenario: Parallel multi-instance failure
- **WHEN** one of three parallel invocations fails after another was checkpointed
- **THEN** retry preserves the committed invocation and reruns only uncommitted work

#### Scenario: Task-loop bound
- **WHEN** a loop condition remains true at its configured maximum
- **THEN** the task is not invoked again and the instance ends with a `task-iteration-limit` business-error outcome

### Requirement: Process deadlines terminate all active work
For a configured process deadline, the runtime SHALL measure elapsed wall-clock time from the persisted queue time or persisted first-claim time, as selected by the source policy. Queue-origin deadlines SHALL apply even before a worker is available; first-claim deadlines SHALL begin only at the first successful claim and SHALL NOT reset on retries, pauses, handoffs, or restarts. On expiry, the instance SHALL become `business-error` with reserved terminal name `timeout`, without an authored error node or retry; no further tokens SHALL advance and in-flight tasks SHALL receive cancellation signals. Timeout SHALL be reconciled while waiting or queued as well as while running, and competing completion/cancellation/timeout transitions SHALL have a single persisted winner.

#### Scenario: Queue-origin expiry without worker
- **WHEN** a queue-origin deadline passes before an instance is claimed
- **THEN** reconciliation reports a timeout business error without running its graph

#### Scenario: First-claim duration survives takeover
- **WHEN** an instance first claimed at time T loses its worker, retries, and is reclaimed
- **THEN** its deadline remains measured from T rather than the new claim time

#### Scenario: Timeout interrupts parallel work
- **WHEN** the configured deadline expires with two tasks in flight
- **THEN** no successor is dispatched, both tasks receive cancellation requests, and the instance reports `business-error` and terminal name `timeout`

### Requirement: Custom asynchronous tasks obey graph execution semantics
The local server and distributed worker SHALL await I/O-capable custom tasks without blocking the async executor or consuming capacity beyond the configured in-flight task limit. Successful outputs SHALL be checked against their declared `.bl` output type before checkpointing or dispatching downstream nodes; task errors and invalid outputs SHALL be execution failures subject to the existing source-defined retry policy. Cancellation and deadlines SHALL prevent further graph advancement and signal in-flight tasks cooperatively, but SHALL NOT guarantee undoing external effects. A custom task whose external effect completed before its output was committed MAY run again after interruption.

#### Scenario: Concurrent custom I/O tasks
- **WHEN** two independent custom tasks are ready and capacity is available
- **THEN** both may wait on I/O concurrently without blocking unrelated task execution

#### Scenario: Invalid custom task result
- **WHEN** a custom task returns data incompatible with its declared `.bl` output type
- **THEN** the attempt fails without checkpointing that result or dispatching successors, following the process retry policy

#### Scenario: Cancel in-flight custom task
- **WHEN** cancellation is accepted while a custom task awaits external I/O
- **THEN** it is signalled and cannot commit a later result or advance the graph, even if its external effect already happened

#### Scenario: Interrupted external effect
- **WHEN** a custom task performs an external effect but its worker is lost before its result is committed
- **THEN** a policy-permitted retry may invoke that task again; exactly-once external effects are not guaranteed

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

### Requirement: Clients can inspect and answer outstanding requests
`GET /instances/{id}` SHALL include outstanding request IDs, prompt, declared response fields and types, and current status. Both local and distributed APIs SHALL accept a JSON object at `POST /instances/{id}/requests/{request_id}/response` only when its keys match that request's declared response ports exactly and its values satisfy their `.bl` types. A distributed API SHALL validate from persisted portable request metadata without loading compiled process code; the worker SHALL also validate before consuming a response. Invalid responses SHALL leave the request outstanding and report a client error. The API SHALL atomically accept at most one response per request and SHALL NOT acknowledge an uncommitted response. An accepted response SHALL remain durable and eventually make an otherwise input-waiting instance eligible for a matching worker. A cancelled, timed-out, or terminal instance SHALL NOT be resumed by a late response. The same HTTP contract SHALL be available from local and distributed servers.

#### Scenario: Submit a valid response
- **WHEN** a client POSTs `{"approved":true}` to an outstanding request with `approved: Bool`
- **THEN** the API accepts it once, persists it, and makes its activation eligible to proceed

#### Scenario: Invalid or duplicate reply
- **WHEN** a client POSTs a missing, extra, or mistyped field, or posts again to a request that already accepted a response
- **THEN** invalid data is rejected without changing the request; an already answered request cannot be overwritten and returns a conflict

#### Scenario: Unknown or stale request
- **WHEN** a client names a nonexistent instance or request, or answers after cancellation, timeout, or completion
- **THEN** the API returns a not-found or conflict response as appropriate and no further graph work is enabled

#### Scenario: Reply races with cancellation
- **WHEN** reply and cancellation or deadline expiration compete for one instance
- **THEN** a single persisted order decides the outcome; once cancellation or timeout wins, the reply cannot advance the graph

### Requirement: Clients can subscribe to current instance state over SSE
Both APIs SHALL expose an SSE stream for an instance, deliver a current persisted snapshot after the stream becomes active, and emit change hints for newly outstanding or resolved input requests and terminal/cancelled outcomes. A stream event SHALL identify the instance and current request state or cause the client to fetch it from `GET /instances/{id}`; events SHALL NOT be the authoritative copy of a request or response. A reconnecting client SHALL receive a fresh snapshot rather than require replay of missed events. The stream SHALL close or report an error for an unknown instance and SHALL NOT expose another instance's data. GET SHALL remain available independently of SSE; clients SHALL NOT need continuous HTTP status polling to observe requests while a healthy stream is connected. Remote clients SHALL use operator-managed authenticated TLS ingress for GET, SSE, and POST, including instance-level access control; the binaries SHALL continue to bind locally by default.

#### Scenario: Initial subscription and reconnect
- **WHEN** a client connects while a request is already outstanding or reconnects after missing an event
- **THEN** it learns the current persisted request state without depending on notification history

#### Scenario: Live request
- **WHEN** an input request is committed while an SSE client watches that instance
- **THEN** a healthy connected client receives an event and can discover the request without continuous status polling

#### Scenario: Unrelated instance
- **WHEN** an event changes a different instance from the one being watched
- **THEN** the client's SSE stream does not disclose that other instance's request or response

### Requirement: Process starts accept optional multipart attachments
The existing process-start route SHALL continue to accept JSON-only requests with unchanged input validation and response shape. It SHALL additionally accept multipart requests containing exactly one JSON `input` part and one or more `files` parts; the JSON part SHALL obey the same process identity and typed start-port rules as an ordinary JSON request. Files SHALL be supplementary attachments, not extra `.bl` input ports. The local API SHALL reject invalid typed input before admitting the instance; the distributed API SHALL retain its existing worker-side typed validation after accepting syntactically valid JSON. A malformed multipart request or missing JSON input SHALL not admit an instance.

#### Scenario: Start with input and two files
- **WHEN** a client POSTs multipart data with `input` containing `{"amount":3}` and two `files` parts to a registered process
- **THEN** the instance is accepted with the same JSON input and two separately stored attachments

#### Scenario: Existing JSON client
- **WHEN** a client POSTs `{"amount":3}` as `application/json` without files
- **THEN** the request follows the existing JSON-only start contract without any new required fields

#### Scenario: Invalid multipart body
- **WHEN** a client sends a missing or duplicate `input` part, invalid JSON, or an unsupported part
- **THEN** the API returns a client error without creating an instance

### Requirement: Input-request replies accept optional multipart attachments
The existing `POST /instances/{id}/requests/{request_id}/response` route SHALL continue to accept JSON-only responses with unchanged field validation and conflict behavior. It SHALL additionally accept multipart data containing exactly one JSON `response` part and one or more `files` parts. The `response` JSON SHALL have exactly the declared response ports and compatible values, validated by the API in both local and distributed modes using its existing persisted request metadata; the worker SHALL validate it again before consumption. Files SHALL be supplementary to the typed response, not extra `.bl` ports. A reply and its attachment references SHALL be accepted together at most once; a malformed body, invalid response, unknown or already answered request, cancelled/terminal instance, or expired deadline SHALL NOT commit either a reply or attachment references.

#### Scenario: Answer with a file
- **WHEN** a client POSTs multipart data with `response` containing `{"approved":true}` and a `files` part to an outstanding request with `approved: Bool`
- **THEN** the response is accepted once, the file is associated with that request, and the same graph activation becomes eligible to resume

#### Scenario: Existing JSON response
- **WHEN** a client POSTs `{"approved":true}` as `application/json` without files
- **THEN** the existing reply validation and acceptance behavior remains unchanged

#### Scenario: Invalid or late multipart reply
- **WHEN** a multipart reply has a duplicate or missing `response` part, invalid typed JSON, or is posted to an answered or cancelled request
- **THEN** the API returns the existing kind of client error or conflict and does not change the accepted reply or attachments

### Requirement: Generated processes transfer values using declared Rust types
The transpiler SHALL generate Rust state and bindings that carry each .bl port's declared Rust representation from its producer to its consumers. The generated Rust function for a multi-output decision SHALL return the same typed result struct on success for direct Rust calls and process execution. The Rust compiler SHALL check the generated typed handoffs, including multi-port decision results, gateway joins, repeated and multi-instance activations, subprocess calls and returns, and end-event bindings. Routes and wait expressions SHALL read typed process values. Generated execution SHALL transfer these values in memory without encoding or decoding JSON as part of a binding. An explicitly dynamic .bl type SHALL retain its declared dynamic semantics.

#### Scenario: A generated handoff uses the producer's Rust type
- **WHEN** a generated decision produces a named record consumed by another decision
- **THEN** the generated crate passes that record as the generated Rust struct and changing the generated producer to an incompatible Rust type causes a compile error

#### Scenario: A direct Rust caller uses a multi-output decision
- **WHEN** Rust code calls a generated decision with a Bool output and a named record output
- **THEN** the caller can access the successful result's fields directly as a Rust bool and the generated record type

#### Scenario: A multi-port decision feeds a branch and a subprocess
- **WHEN** a decision returns a Bool port used by a route and a record port bound to a subprocess
- **THEN** the route reads the Boolean and the child receives the record in its Rust type without a JSON conversion at either handoff

#### Scenario: Repeated work preserves types and ordering
- **WHEN** a multi-instance task consumes a typed list and completes its items out of order
- **THEN** the next step receives a list of the declared result type in the original input order

### Requirement: Generated processes validate serialized data at the execution boundary
The local and distributed runtimes SHALL decode and validate external inputs and replies before those values enter generated process state. After a restart or worker handoff, the executor SHALL restore typed values from checkpoints written by the current runtime for the matching process without replaying committed work. The executor SHALL reject unsupported checkpoint formats and incompatible persisted values before dispatch. Persisted request metadata, checkpoint-before-dispatch ordering, and claim fencing SHALL retain their existing semantics.

#### Scenario: Restart with committed typed state
- **WHEN** a worker resumes a matching process from a checkpoint written by the current runtime with a committed record-valued result and pending dependent work
- **THEN** it restores the record into typed state and starts only the work still eligible to run

#### Scenario: Restore detects invalid data before dispatch
- **WHEN** a checkpoint uses an unsupported format or stores a value incompatible with its compiled port type
- **THEN** recovery reports a checkpoint error and dispatches no tasks from that state

### Requirement: Process table handoffs preserve row identity
Generated process state and port transfers SHALL preserve the named row type of declared tables between decisions, requests, subprocesses and normal ends. Transfers between matching typed ports SHALL NOT encode and decode JSON to perform a binding. Restoring serialized data SHALL validate the declared row type before dispatch.

#### Scenario: A typed table passes through a child
- **WHEN** a typed request supplies a table consumed by a child and returned to a parent decision
- **THEN** the generated path retains the row type and exposes the declared columns and rows at the external boundary

#### Scenario: Worker restart with a table
- **WHEN** a current checkpoint contains a committed table and unfinished dependent work
- **THEN** a worker restores the typed table without replaying the producer, and rejects incompatible cells before dispatch

### Requirement: Work can complete only through its permitted transition
The generated Rust interface SHALL bind executable work to its producer, permitted result type and completion action. A caller SHALL NOT be able to pair an arbitrary activation identifier with a scope-wide result or substitute another producer's completion through the safe interface. This SHALL hold when producers share a Rust value type. The executor SHALL verify dynamic activation identity and eligibility before committing a result.

#### Scenario: Same type from another task
- **WHEN** a Rust caller attempts to submit one task's completion through another task's transition and both return Number
- **THEN** the Rust compiler rejects the substitution

#### Scenario: Wrong role for a result
- **WHEN** Rust code supplies an individual item as an aggregate, a branch part as a terminal result, a task result as a reply or a child start as a return
- **THEN** the public typed interface rejects the invalid combination at compilation

#### Scenario: Stale completion of the same task
- **WHEN** a completion arrives for an already committed, cancelled or superseded activation of the same node
- **THEN** the executor rejects it without overwriting committed work or starting successors

### Requirement: Only validated execution state can advance
The executor SHALL distinguish runnable tasks, batch items, pending continuations, timers, input requests and child calls in live state. Each kind SHALL carry the data necessary for its transition. Serialized state SHALL require validation against the compiled process before it can be advanced. Local and distributed execution SHALL retain checkpoint-before-dispatch ordering and ownership checks.

#### Scenario: Incomplete work description
- **WHEN** Rust code tries to construct runnable batch work without an item position or to dispatch a waiting request as a task
- **THEN** the safe execution interface prevents the invalid construction at compilation

#### Scenario: Misplaced saved work
- **WHEN** a saved value or activation is structurally valid but belongs to a different role, node, child path or split generation
- **THEN** recovery reports the mismatch before dispatch and leaves durable progress intact

#### Scenario: A worker resumes after concurrent work
- **WHEN** a worker takes over after out-of-order batch results, partial joins or an outstanding child request have been saved
- **THEN** it resumes only eligible work, preserves branch and item order, and fences the old owner's writes

### Requirement: HTTP work is bound to one typed activation
The executor SHALL run outbound calls asynchronously within the shared task limit. Each call SHALL bind the request, allowed result types and completion to one producer and activation. The executor SHALL validate the response at the boundary and commit its typed outcome and selected route before dispatching a successor. Live bindings SHALL NOT carry raw JSON. Cancellation or deadline expiry SHALL stop pending dispatch and signal active calls without promising to undo external effects.

#### Scenario: Concurrent calls
- **WHEN** two branches call separate services with one task permit
- **THEN** at most one call is in flight, waiting for I/O does not block the executor, and each completion belongs to the initiating branch

#### Scenario: Wrong producer
- **WHEN** a Rust consumer attempts to substitute another HTTP producer's completion with the same response type
- **THEN** the consumer fails to compile

#### Scenario: Persistence failure
- **WHEN** the response arrives but the outcome checkpoint cannot be confirmed
- **THEN** no downstream work runs on that result and recovery uses the last durable state

### Requirement: Call attempts have a durable retry budget
The runtime SHALL commit an attempt reservation before each send. With no node retry declaration it SHALL permit at most one send per activation. Only GET and a POST declaring `idempotency provider;` SHALL permit additional attempts. For such a POST, every send SHALL carry the same opaque `Idempotency-Key` and identical business payload for that activation. A new activation SHALL receive a new key. Retryable outcomes SHALL be limited to transient connection failures, timeouts, interrupted responses, 408, 429, 500, 502, 503 and 504. Additional attempts SHALL obey both the declared count and elapsed window from the first reservation, with exponential delay and no hidden client retries. Retry waits SHALL persist without retaining a task permit. Process and child retries SHALL NOT reset the HTTP budget.

#### Scenario: Provider deduplication after a lost response
- **WHEN** a local provider records an effect, drops the reply and accepts the retry under the same key
- **THEN** both requests have matching keys and payloads, the deduplicating provider records one effect, and the worker commits only one result

#### Scenario: Delayed retry
- **WHEN** a GET receives 503 and a retry is allowed
- **THEN** the worker saves the next eligible time, frees the permit and resumes no earlier than that time, including across restart

#### Scenario: Limit reached
- **WHEN** the count is spent or the next retry falls outside the allowed window
- **THEN** the node resolves the failure or uncertainty once, and a later process retry cannot send again for this activation

#### Scenario: Restart with unresolved POST
- **WHEN** local recovery permits another process attempt and a single-attempt POST has a reservation with no committed outcome
- **THEN** the worker treats the effect as uncertain without sending again, even if the crash preceded transmission

#### Scenario: Invalid saved state
- **WHEN** a saved call has a mismatched owner, changed request, invalid attempt count or impossible retry timing
- **THEN** recovery reports the inconsistency without sending or overwriting committed progress

### Requirement: Call recovery keeps its original transport and destination
Before the first attempt the executor SHALL bind the activation to the selected transport, service, method, resolved destination and business request. It SHALL reject a change to any of those during replay, without sending, consuming another attempt or changing committed progress. Credentials are resolved separately. Mock execution SHALL persist consumed sequence positions and invocation counts within the isolated run, separately from production state.

#### Scenario: Restart with changed configuration
- **WHEN** a local call is waiting to retry and the worker restarts with another valid base URL
- **THEN** it refuses to resend that call, while a fresh instance can use the new destination

#### Scenario: Rotate a token
- **WHEN** only the credential file contents change for the same validated origin
- **THEN** an eligible retry uses the current token and retains its request identity and budget

#### Scenario: Isolated mock retries
- **WHEN** an isolated process retries a call after consuming a mock response
- **THEN** it consumes the next response without resetting the sequence or allowing live dispatch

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
