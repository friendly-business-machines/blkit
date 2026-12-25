# Source names and type resolution

## ADDED Requirements

### Requirement: Type references resolve only to well-formed types
The compiler SHALL resolve types recursively against built-in types and domain types in the declaration scope. Declaring a process, task, decision or graph peer SHALL NOT introduce a type. Validation SHALL reject missing type arguments and records with infinite by-value layout before emitting Rust. Nullable and dictionary entry fields store their elements by value.

#### Scenario: A process name resembles a Rust primitive
- **WHEN** a process named `f64` exists and a port is declared as `f64` or `List<f64>` without a corresponding domain type
- **THEN** the compiler reports an unknown type at the type reference

#### Scenario: An entry omits its value type
- **WHEN** a field or port uses bare `DictionaryEntry`
- **THEN** the compiler reports that a value type is required

#### Scenario: By-value recursion through an entry
- **WHEN** a record directly or indirectly contains itself through dictionary entries and optional fields alone
- **THEN** validation identifies the recursive record and emits no Rust

#### Scenario: Indirection breaks the layout cycle
- **WHEN** a record's recursive field is a list of entries containing that record
- **THEN** the declaration compiles and a finite nested value round trips

### Requirement: Generated Rust names preserve source meaning
The compiler SHALL isolate generated helpers and references to Rust support types from legal source declarations. It SHALL preserve the source field names in serialized data.

#### Scenario: A domain name overlaps a Rust support type
- **WHEN** a decision accepts and returns a record named `Result`
- **THEN** the generated consumer compiles and returns that record with its declared fields
