# Business language

## MODIFIED Requirements

### Requirement: Processes declare their task graph in `.bl`
The language SHALL support process graphs assembled from named peer start, decision-task, HTTP request, gateway, join, wait, subprocess, and terminal nodes connected by explicit `flow` and typed `bind` statements. Graph nodes SHALL use their specific kind as the declaration keyword and enclose their properties in `{ ... }`. Both `decision_task` and `http_request` SHALL be permitted as authored tasks. The compiler SHALL reject unknown or duplicate nodes, unreachable nodes or terminals, dead-end routes, invalid gateway split/join pairing, and unavailable/mistyped bindings. Cycles SHALL require a positive process deadline; backward flow SHALL NOT enter a start event or cause unmatched joins. An old `node <name> = <kind>` declaration, `link`, generic `task`, business-rule call, process signature, implicit sequencing, or process-level `return` SHALL NOT be accepted.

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

## ADDED Requirements

### Requirement: HTTP destinations refer to named services
A project SHALL declare a named service in the same namespace and version as its requests using `http_service carrier { auth bearer; }` or an empty body for anonymous access. Services SHALL have unique lowercase ASCII identifiers starting with a letter and containing only letters, digits and underscores. Each `http_request` SHALL declare exactly one `service` reference and a literal `path` beginning with one slash. The path SHALL contain only slash-separated unreserved segments, with no dot segments, encoding, authority, scheme, query, fragment or interpolation. A single slash denotes the root. Inline URLs, credentials and per-node authentication overrides SHALL fail validation.

#### Scenario: Shared service
- **WHEN** two requests in separate files reference the same declared carrier at different paths
- **THEN** both resolve at transpilation without any endpoint or token settings and share its authentication policy

#### Scenario: Invalid destination
- **WHEN** a reference is unknown, duplicated or in a different version, or the path could change the destination or escape the service path
- **THEN** compilation identifies the offending declaration before emitting Rust

### Requirement: HTTP declarations have statically checked mappings
A named `http_request` SHALL resolve within its project namespace and version. It SHALL have typed inputs, exactly one typed success output, a literal method, a service reference and a fixed path. GET SHALL allow an optional `query` mapping of non-null scalar inputs and no body. POST SHALL require a `body` object mapping and no query. Mapping entries SHALL have unique wire names and reference declared inputs. Unsupported methods, types, expressions, malformed or duplicate properties and invalid policies SHALL have source diagnostics before Rust emission.

#### Scenario: Request and process in separate files
- **WHEN** a process binds a String postcode and Number weight to a POST declared in another file of its scope
- **THEN** the compiler resolves the inputs and the named ShippingQuote response, including a downstream binding to that response

#### Scenario: Bad mapping or binding
- **WHEN** a mapping references an unknown port, repeats a JSON field, uses a list as a GET parameter or receives an incompatible binding
- **THEN** validation identifies the offending source location without sending a request or producing Rust

#### Scenario: Method and policy checks
- **WHEN** a declaration uses a dynamic destination, a GET body, a missing POST body, multiple outputs, a zero timeout, an unbounded retry or a POST retry without provider deduplication
- **THEN** transpilation fails at the declaration

### Requirement: HTTP outcomes restrict data availability
An HTTP node SHALL have one ordinary success flow and at most one each of `on http_failure` and `on uncertain`. Only POST SHALL admit the uncertain route. Each exceptional route SHALL expose only the node's diagnostic ports `reason: String` and `status: Number?` from this call. These names SHALL be reserved on this peer. Existing upstream values remain subject to normal availability rules. HTTP outcome labels SHALL be exclusive to HTTP nodes. Subprocess outcome labels and decision-task iteration modifiers SHALL be rejected on HTTP nodes.

#### Scenario: Distinct outcomes
- **WHEN** a successful quote goes to pricing and a failed call goes to manual review
- **THEN** pricing can bind the quote and review can bind the reason and nullable status

#### Scenario: Invalid result access
- **WHEN** an exceptional branch reads the quote, a success branch reads the failure reason, or a merged route may lack its required input
- **THEN** the compiler rejects the read even if an earlier visit produced a value

#### Scenario: Invalid flow labels
- **WHEN** an HTTP peer has duplicate handlers, no ordinary successor or an `on error` edge, or a decision task uses `on http_failure`
- **THEN** the compiler rejects the graph
