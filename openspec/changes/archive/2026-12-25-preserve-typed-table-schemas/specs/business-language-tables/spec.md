# Typed table interfaces

## ADDED Requirements

### Requirement: Declared table row types survive Rust generation
Every declared `Table<Row>` SHALL have a Rust representation that distinguishes its named row from other declarations, including rows with identical fields. This distinction SHALL extend through input and output ports, record fields, nullable positions, collections and multi-output results. Converting a dynamic table to a declared schema SHALL validate the complete schema and cell values.

#### Scenario: Substituting a different row type
- **WHEN** a Rust consumer passes a table typed for one record to a decision expecting another, even if both have the same declared fields
- **THEN** Rust rejects the call at compilation and accepts the matching call

#### Scenario: A nested table has incompatible cells
- **WHEN** a raw or serialized table has a wrong column order, a missing field, a wrong cell type or a null in a required column inside a nested value
- **THEN** typed construction fails before the value enters the decision

#### Scenario: Typed transformations
- **WHEN** a projection, join, group or collection expression produces a table with a declared output row
- **THEN** the result has the declared Rust row type and preserves column order, empty schemas, nullable cells and decimal precision

#### Scenario: Cross-schema operations remain available
- **WHEN** a valid table operation combines differing named schemas under its existing column rules
- **THEN** generated Rust executes the operation and checks its result against the declared output
