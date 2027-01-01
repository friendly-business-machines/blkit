## ADDED Requirements

### Requirement: Attached events use qualified control sources

A peer `boundary_condition`, `boundary_timer` or `boundary_error` SHALL declare one local event name and a braced body with exactly one `attached_to <activity>;`. Resolve by activity and event within the namespace/version. Only a process using `flow <activity>.<event> -> <target>;` SHALL enable that attachment. Require exactly one such edge per enabled pair, a reachable host and an ordinary target. Reject duplicate pairs, a same-host port collision, unknown or mismatched references, bare event sources, inbound event edges and extra flow modifiers. Preserve existing value references and ordinary flow and binding checks.

Conditions and timers SHALL accept `decision_task`, `input_request`, `pause_for`, `pause_until`, `subprocess`, `http_request` and `ai_task` as hosts. Require exactly one `interrupting true;` or `interrupting false;` for either kind. A timer SHALL require one positive literal `duration` using pause duration syntax. A condition SHALL require one `when` expression of type Bool. Reject invalid, duplicate or missing properties before Rust emission.

#### Scenario: Per-process event selection

- **WHEN** two processes use the same activity and only one declares a flow qualified by its attached event name
- **THEN** the compiler resolves the activity and event regardless of file order and enables the event only in the process with the qualified flow

#### Scenario: Wrong endpoint

- **WHEN** a flow uses the event name alone, attaches it to a different host without a matching declaration, names an event as a target or treats an ordinary port as a flow source
- **THEN** validation identifies the invalid endpoint and emits no Rust

#### Scenario: Incorrect declaration

- **WHEN** a timer has zero duration, a condition has a numeric predicate, a conditional declaration omits its mode or a host is a gateway
- **THEN** the diagnostic identifies the offending declaration

### Requirement: Event expressions and routes remain typed

Boundary conditions SHALL read in-scope values available at activity entry and explicitly referenced typed business outputs from identifiable concurrent siblings of a common AND or OR split in that visit. Allow a sibling output to become available after entry only within this predicate. Reject ambiguous producers, other scopes, future sequential outputs, the attached activity's own result, and clock-dependent expressions. Reject any binding relying solely on a predicate's access to a sibling. Check event paths for reachability, bounded cycles, binding coverage, matching joins and terminal shape alongside ordinary paths. Interrupting paths SHALL satisfy the replaced branch's obligations or take a legal scope terminal. Non-interrupting paths SHALL complete locally at a named `boundary_end <name> {}` without joining the main path, escaping the branch or supplying a process result. Reject a branch end on an ordinary path.

#### Scenario: Sibling may publish later

- **WHEN** a condition references a typed output that a sibling of the same parallel split may publish after the host starts
- **THEN** the compiler accepts the observation and continues to reject a direct ordinary binding across those branches before the join

#### Scenario: No fabricated output

- **WHEN** a timer route reads the interrupted host's success output, even after merging with a success path or on a later loop visit
- **THEN** compilation rejects the unavailable value

#### Scenario: Side branch closure

- **WHEN** one non-interrupting path ends at its own `boundary_end` and another attempts to contribute to the host's join
- **THEN** the first path is legal and the second is rejected

### Requirement: Error filters match modeled outcomes

A `boundary_error` SHALL accept an optional `when` Bool filter and SHALL always interrupt. Reject `interrupting false`. Support the existing HTTP failure and POST uncertainty, AI failure, refusal and uncertainty, and child error outcomes. Expose `outcome: String` to the filter with the source's existing outcome label, `reason: String` for the stable reason or child terminal name, and `status: Number?` only for HTTP and AI. Preserve the existing HTTP and AI diagnostic ports on matching paths. Child errors SHALL supply no normal child output. Reject other host kinds, multiple catch-alls, filters after a catch-all, and mixing error boundaries with existing error-family `on` flows on the same host within one process. Child `on cancel` and `on terminate` remain separate.

#### Scenario: Named child handler

- **WHEN** a subprocess has a `boundary_error` whose filter compares `reason` to a named child error
- **THEN** only that named child error matches the filter and a child cancellation never matches it

#### Scenario: Conflicting handlers

- **WHEN** an AI call with a bound error event also has an `on ai_failure` flow in that process
- **THEN** the compiler diagnoses conflicting routing before code generation

#### Scenario: Compatibility

- **WHEN** existing HTTP, AI and child outcome flows have no attached error handlers
- **THEN** they validate with their previous restrictions and behavior

## MODIFIED Requirements

### Requirement: Processes declare their task graph in `.bl`
The language SHALL support process graphs assembled from named peer start, decision-task, HTTP request, AI inference, gateway, join, wait, subprocess, attached boundary events, branch ends and terminal nodes connected by explicit `flow` and typed `bind` statements. Graph nodes SHALL use their specific kind as the declaration keyword and enclose their properties in `{ ... }`. `decision_task`, `http_request` and `ai_task` SHALL be permitted as authored tasks. The compiler SHALL reject unknown or duplicate nodes, unreachable nodes or terminals, dead-end routes, invalid gateway split/join pairing, and unavailable/mistyped bindings. Cycles SHALL require a positive process deadline. Backward flow SHALL NOT enter a start event or cause unmatched joins. An old `node <name> = <kind>` declaration, `link`, generic `task`, business-rule call, process signature, implicit sequencing, or process-level `return` SHALL NOT be accepted.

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

#### Scenario: Boundary edges participate in cycle checks
- **WHEN** a handler routes back to its host without a process deadline
- **THEN** compilation rejects the unbounded cycle

### Requirement: Process graphs end in named terminal nodes
A process graph SHALL connect through `flow` to named, braced terminal-event peers of kind `end_event`, `error_event`, `cancel_event`, or `terminate_event`. A normal end event SHALL require bound, typed input ports. A named error event SHALL identify the business error and require no normal output. Cancel and terminate events SHALL require no normal output. Top-level terminals SHALL apply to the instance. Child terminals SHALL end only the child scope before handling or propagation. Each non-interrupting event branch SHALL instead have its own local `boundary_end` with no ports or outgoing flows. No compensation is implied.

#### Scenario: Normal typed end
- **WHEN** a reachable `end_event done { input result: Number; }` receives a compatible bound result
- **THEN** validation accepts the output

#### Scenario: Modeled business error
- **WHEN** a route flows to a named `error_event` peer
- **THEN** validation accepts it without a normal result on that route

#### Scenario: Incompatible normal end
- **WHEN** a `Bool` output is bound to a `Number` end-event input
- **THEN** validation rejects the binding

#### Scenario: Child terminal is scoped
- **WHEN** a subprocess reaches `cancel_event` and its caller handles `on cancel`
- **THEN** the child scope ends and the parent follows its handler

#### Scenario: Local branch end
- **WHEN** an additional event path reaches its own branch end
- **THEN** the normal result shape remains determined solely by the process end events
