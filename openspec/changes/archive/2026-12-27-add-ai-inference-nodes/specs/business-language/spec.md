## MODIFIED Requirements

### Requirement: Processes declare their task graph in `.bl`
The language SHALL support process graphs assembled from named peer start, decision-task, HTTP request, AI inference, gateway, join, wait, subprocess, and terminal nodes connected by explicit `flow` and typed `bind` statements. Graph nodes SHALL use their specific kind as the declaration keyword and enclose their properties in `{ ... }`. `decision_task`, `http_request` and `ai_task` SHALL be permitted as authored tasks. The compiler SHALL reject unknown or duplicate nodes, unreachable nodes or terminals, dead-end routes, invalid gateway split/join pairing, and unavailable/mistyped bindings. Cycles SHALL require a positive process deadline; backward flow SHALL NOT enter a start event or cause unmatched joins. An old `node <name> = <kind>` declaration, `link`, generic `task`, business-rule call, process signature, implicit sequencing, or process-level `return` SHALL NOT be accepted.

#### Scenario: Valid source-defined process map
- **WHEN** a process connects a start event, a decision task, and an end event with typed flow and bindings
- **THEN** validation accepts the graph without redeclaring any of those nodes inside the process

#### Scenario: Invalid graph link
- **WHEN** flow references a missing peer, strands a route, or bind references an unavailable output
- **THEN** validation fails before emitting Rust

#### Scenario: Bounded cyclic graph
- **WHEN** a graph contains a reachable backward flow, a valid exit, and a positive process deadline
- **THEN** repeated node visits are accepted

#### Scenario: Cycle without deadline
- **WHEN** a graph has a directed cycle without a positive process deadline
- **THEN** validation rejects it before Rust generation

#### Scenario: Existing process stays valid
- **WHEN** an existing process is migrated to braced peers, typed `flow` and `bind`, and supported decision-task nodes
- **THEN** its business behavior can still validate and execute, while its unmigrated legacy syntax is rejected

#### Scenario: Route a typed inference result
- **WHEN** a process binds a start event’s `String` output to an AI task with no attachments and its typed result to a decision
- **THEN** the graph validates with ordinary flow and binding rules

## ADDED Requirements

### Requirement: AI peers have static interfaces
An `ai_service NAME {}` declaration SHALL identify a logical service by lowercase ASCII identifier beginning with a letter. Each `ai_task` SHALL resolve one such service in its namespace and version and declare a nonempty literal prompt, one or more named typed inputs, one typed business output, optional derived file outputs and an optional positive timeout. Inputs and business results SHALL support Bool, String, exact Number, lists, named dictionaries and nullable variants. File inputs SHALL use `Attachment`. BLKit SHALL reject duplicate declarations, invalid bindings, recursive or unsupported schemas, provider settings, prompt expressions, tools, retries and iteration modifiers before Rust emission.

#### Scenario: Reuse a service across files
- **WHEN** a service, task and process are in separate files of one scope
- **THEN** file order has no effect and the generated Rust exposes the declared result type

#### Scenario: Disallowed controls
- **WHEN** a node selects a model, specifies credentials, requests command execution or references another namespace's service
- **THEN** the compiler reports the offending location and emits no Rust

### Requirement: AI results depend on the selected route
Each AI node SHALL have exactly one success flow and at most one each of `on ai_failure`, `on ai_refusal` and `on ai_uncertain`. Only success SHALL expose the business and file outputs. Only exceptional routes SHALL expose reserved `reason: String` and `status: Number?` ports for that call. Labels SHALL be exclusive to AI nodes. Availability proofs SHALL cover merged routes and repeated visits.

#### Scenario: Manual review
- **WHEN** a refusal goes to a human review task
- **THEN** the diagnostic code is available there and the typed result is unavailable even after a previous successful visit

#### Scenario: Crossed ports
- **WHEN** a success branch reads status or a merged path may lack the generated document
- **THEN** compilation fails before Rust generation
