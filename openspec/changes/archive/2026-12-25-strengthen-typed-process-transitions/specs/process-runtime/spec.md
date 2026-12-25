# Typed work and completions

## ADDED Requirements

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
