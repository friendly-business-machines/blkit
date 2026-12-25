# Process value availability

## ADDED Requirements

### Requirement: Alternative bindings cover every incoming route
For each required input the compiler SHALL establish that exactly one binding supplies a value on every control path reaching the consumer, accounting for selected branches, joins and repeated visits. A declared nullable value supplied as null SHALL count as present. Paths terminating before the consumer SHALL NOT require a binding there.

#### Scenario: Missing third XOR alternative
- **WHEN** three XOR branches reach a consumer with a required input bound only from the first two branches
- **THEN** validation identifies the unsupplied input before Rust emission

#### Scenario: A branch bypasses its producer
- **WHEN** an outer XOR alternative can reach the consumer along an inner branch bypassing that alternative's producer
- **THEN** the compiler rejects the incomplete binding even if every outer branch has a candidate

#### Scenario: Complete alternatives and early termination
- **WHEN** each continuing branch supplies one value and another branch terminates early
- **THEN** the process compiles and each continuing route delivers its own value

### Requirement: Expressions read outputs available at their evaluation point
The compiler SHALL check reads in bindings, predicates, repetition and batch expressions at the phase when they execute. A subprocess normal result SHALL be available only after success. A prior activation SHALL NOT substitute for a missing result on a new visit.

#### Scenario: Loop initialization before the first result
- **WHEN** a pre-check loop initializes its result from that same task's result
- **THEN** validation reports an unavailable output at the initializer

#### Scenario: Batch reads its own collection
- **WHEN** a multi-instance task uses its own collected result as the source of its items
- **THEN** validation reports an unavailable output before generating Rust

#### Scenario: Loop condition after initialization
- **WHEN** a pre-check condition reads a task result initialized from a start value or a post-check condition reads the completed result
- **THEN** validation accepts the read and generated execution observes the current value

#### Scenario: Exceptional child path
- **WHEN** an error, cancellation or termination route reaches a guard that references the unsuccessful child's normal result
- **THEN** the compiler rejects the guard, including when intermediate nodes separate the guard from the child

#### Scenario: Join result across repeated visits
- **WHEN** a loop revisits a split and reaches a consumer through a corresponding join
- **THEN** a binding to the current join result succeeds and a branch-specific read unavailable on a later visit is rejected
