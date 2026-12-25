# Table handoffs

## ADDED Requirements

### Requirement: Process table handoffs preserve row identity
Generated process state and port transfers SHALL preserve the named row type of declared tables between decisions, requests, subprocesses and normal ends. Transfers between matching typed ports SHALL NOT encode and decode JSON to perform a binding. Restoring serialized data SHALL validate the declared row type before dispatch.

#### Scenario: A typed table passes through a child
- **WHEN** a typed request supplies a table consumed by a child and returned to a parent decision
- **THEN** the generated path retains the row type and exposes the declared columns and rows at the external boundary

#### Scenario: Worker restart with a table
- **WHEN** a current checkpoint contains a committed table and unfinished dependent work
- **THEN** a worker restores the typed table without replaying the producer, and rejects incompatible cells before dispatch
