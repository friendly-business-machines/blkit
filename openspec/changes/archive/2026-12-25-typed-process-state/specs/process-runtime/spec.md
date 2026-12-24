# Process runtime spec delta

## ADDED Requirements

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
