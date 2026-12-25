# Knowledge definitions

## ADDED Requirements

### Requirement: Knowledge captures retain their defining scope
A knowledge body SHALL use the declared types and values of its parameters and captured task inputs and node outputs. A caller's local bindings SHALL NOT change those captures. Task dependencies through knowledge calls SHALL be evaluated before the caller.

#### Scenario: A caller shadows an input
- **WHEN** `original()` captures input `amount` with value 7 and the caller evaluates `for amount in [1] return original()`
- **THEN** the result is `[7]` and ordinary references to the loop variable in the caller still read 1

#### Scenario: Arithmetic on a captured number
- **WHEN** a knowledge function adds 1 to a captured Number input of 7
- **THEN** the generated Rust compiles and the function returns the Number 8

#### Scenario: A nested call captures a node
- **WHEN** an outer knowledge function calls another that reads an earlier decision node and a caller uses the same local name
- **THEN** the inner function reads the node's declared result

### Requirement: Knowledge dependency checks cover nested expression outputs
The transpiler SHALL detect direct and indirect recursion through every supported expression form, including named table outputs. It SHALL issue a source diagnostic before expanding a recursive call.

#### Scenario: Recursive column calculation
- **WHEN** a knowledge definition calls itself through a `withColumn` output expression
- **THEN** validation reports a cycle without aborting the compiler

#### Scenario: Indirect recursion through an aggregate
- **WHEN** two knowledge definitions form a cycle through an aggregate output
- **THEN** validation reports the cycle before generating Rust
