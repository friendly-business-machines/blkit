# boundary-events Specification

## Purpose

Let a process react to changing business data, elapsed time or a modeled error during one activity visit, while preserving the outcome across interruptions and retries.

## Requirements
### Requirement: Events follow the lifetime of one activation

An activity SHALL arm its selected boundaries at entry, before publishing a request, dispatching work or entering a wait. They SHALL remain active through suspension and close on completion, interruption or scope termination. A repeated visit, concurrent child call or later split generation SHALL have independent event state. Loop and multi-instance modifiers on a task SHALL attach events to the whole invocation, including a zero-item invocation, with one entry and one close.

#### Scenario: New visit

- **WHEN** a loop visits the same input request twice and the first visit ended normally
- **THEN** the second visit arms fresh events and neither a late reply nor a timer from the first visit affects it

#### Scenario: Parallel batch

- **WHEN** a boundary interrupts a multi-instance task with two finished items and three outstanding items
- **THEN** one handler runs, outstanding work is signalled to stop and no partial aggregate is exposed

### Requirement: Conditions observe changing data

The runtime SHALL evaluate a condition on entry and on each relevant committed change while attached, including changes produced by a concurrent branch before its join. Use the last committed output from the current enclosing split visit in the same scope. Until all required values exist, the condition SHALL remain pending. A present nullable value counts as available. A true initial or first available result SHALL fire. For a continuing subscription another firing SHALL require a subsequent false result followed by true. Polling, unrelated commits, duplicate delivery and restoration alone SHALL NOT trigger another firing. Evaluation errors SHALL follow execution failure policy.

#### Scenario: Condition true on entry

- **WHEN** an interrupting condition is true at activity entry
- **THEN** the handler runs before any work is dispatched or any input request becomes visible

#### Scenario: First available value during an input wait

- **WHEN** a request is open and a parallel branch commits the last missing value for an interrupting condition, making it true
- **THEN** the handler replaces the request without waiting for a reply or a join

#### Scenario: Condition changes during an in-flight call

- **WHEN** a sibling commits an output that changes an interrupting condition from false to true while the host call is in flight
- **THEN** the runtime selects the handler without waiting for the call to return and a late result cannot advance the interrupted activity

#### Scenario: Repeated notification

- **WHEN** a non-interrupting condition observes unavailable, false, true, true, a restart, false and true in the same active visit
- **THEN** it creates exactly two distinct branches and leaves the activity active

### Requirement: Timers use durable elapsed time

The runtime SHALL compute one absolute due instant per boundary from activity entry plus the positive duration. The timer SHALL become eligible once at or after that instant, including during an input wait, timed pause, nested child or in-flight call. Completion before firing closes the subscription. Recovery SHALL preserve the original instant and firing history, including when a due timer awaits a capable worker. A non-interrupting timer SHALL leave the original activity and its own timeout unchanged.

#### Scenario: Non-interrupting timer due during downtime

- **WHEN** a worker stops before a non-interrupting timer becomes due and a successor resumes the still-open request after the due instant
- **THEN** the successor starts the timer branch once and the original request remains answerable with its original ID

#### Scenario: Earlier timer interrupts a pause

- **WHEN** a two-minute interrupting timer is attached to a ten-minute pause
- **THEN** the instance becomes eligible after two minutes and committing the handler invalidates the original wake

### Requirement: Errors select one route

An error event SHALL be interrupting and match a final modeled failure of its host. Within the active process the first matching filtered handler in qualified flow order SHALL win, followed by the optional unfiltered handler. An unmatched outcome SHALL retain its ordinary propagation or failure semantics. The runtime SHALL retain all existing attempt limits, uncertainty classifications and reservation rules. It SHALL NOT treat an infrastructure failure, cancellation, loss of ownership or the enclosing process deadline as a catchable error.

#### Scenario: Specific error before fallback

- **WHEN** an HTTP failure satisfies two filters and a catch-all exists
- **THEN** only the first matching filter's route executes with that call's diagnostic values

#### Scenario: Unmatched child error

- **WHEN** a child ends in a named error and none of its attached filters match or provide a fallback
- **THEN** the same child error propagates as it would for an unhandled child

### Requirement: Interruption and additional branches preserve control flow

For an interrupting event the runtime SHALL replace only the affected activation and descendants with its handler on the same incoming branch, preserving split identity and join obligations. It SHALL invalidate outstanding work, signal cancellation and reject late completions. A non-interrupting firing SHALL start an independently identified branch with a snapshot of the available inputs. Each such branch SHALL run to its own `boundary_end` or be stopped by scope termination. It SHALL neither consume the host's join slot nor publish the process result. Previously fired branches survive host completion or interruption while the scope remains active.

#### Scenario: Interrupted branch rejoins

- **WHEN** an interrupting timer replaces one branch of a parallel split and its fallback supplies that branch's join input
- **THEN** the join consumes that input once and retains the other branch's committed work

#### Scenario: Activity finishes before a side branch

- **WHEN** the activity completes normally while a non-interrupting branch is running
- **THEN** the ordinary route continues and the side branch can finish independently without a second normal result

#### Scenario: Cancellation of concurrent work

- **WHEN** the process is cancelled with an open host and an active side branch
- **THEN** both stop and no pending boundary can restart either path
