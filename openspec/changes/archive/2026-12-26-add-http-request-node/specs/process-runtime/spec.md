# Process runtime

## ADDED Requirements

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
