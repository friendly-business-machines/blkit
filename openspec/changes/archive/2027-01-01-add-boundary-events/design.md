# Design

## Context

A graph already has typed activation fields, split generations, nested checkpoints and input requests. `graph.rs` treats an outcome as a modifier on an ordinary source. `runtime/scheduler.rs` coordinates replies, due work and completion. Both stores distinguish a timed wait from a wait requiring input. These are the integration points for the three triggers in the [proposal](proposal.md).

## Goals / Non-Goals

Give authors one attachment syntax across activity kinds. Let committed data from a parallel branch trigger a condition while its host is running or suspended, before either branch reaches a join. Keep branch ownership, typed bindings and durable recovery explicit. Preserve existing sources, direct graph consumers and provider safety rules.

The first version has one-shot elapsed timers and existing modeled failures. Recurring schedules, external signals, arbitrary mutable process variables, polling external data, compensation, ML tasks and BPMN import/export are outside this change.

## Decisions

### Qualify control by activity

Declare each event as a braced peer with an `attached_to` activity. A process enables the event with `flow <activity>.<event> -> <target>;`. Another process can reuse the activity with a different set of handlers.

| Declaration | Trigger | Effect |
| --- | --- | --- |
| `boundary_condition` | A typed `when` expression becomes true | Interrupt or start an additional branch |
| `boundary_timer` | A positive `duration` elapses after entry | Interrupt or start an additional branch once |
| `boundary_error` | A final modeled failure matches the optional `when` filter | Interrupt and take one matching route |

Parse the source as an activity plus an optional event component in both parsing and diagnostic paths. In a value expression a dotted name keeps its port meaning. Index events by scope, host and event name during project merge. Validate activated edges per process, including indirect cycles, matching joins, valid terminal paths and definite assignment. A bare event as a source would lose ownership when two activities share a handler name.

Compile the declarations to typed condition and error predicates, dependency indexes and event routes. Use additive generated metadata via a defaulted graph trait hook or equivalent compatible extension, preserving existing Rust graph literals. Avoid inventing output ports or parsing dotted strings at runtime. Keep individual event branches visible to reachability and HTTP/AI dependency discovery.

### Observe typed changes while the activity is active

A check on completion would miss changes during a long-running call or an indefinite wait. Evaluate at entry and within the transition publishing a referenced output. Index observers by producer, child invocation and enclosing split generation. Retain the latest typed value of each watched producer for that open generation, even when the producer reached the join first. Reclaim the observation state when the generation closes. An unselected OR sibling contributes no value. A new split generation starts empty.

A subscription uses the host's incoming fields and the permitted sibling observations. A missing producer leaves evaluation pending. A present null participates in typed evaluation. Keep the previous Boolean result and a firing counter. A transition to true, including the first available true, fires. Repeated true updates cannot multiply branches. Generate no ordinary cross-branch binding from this visibility. Timers handle elapsed time, so conditions need no polling clock.

### Keep branch identity and result ownership explicit

Key each subscription by the instance, child activation path, activity visit and declared event. Use the group identity across batch items and loop iterations. An interrupting event revokes the visit, its live descendants and any still-open requests in that subtree. Preserve its incoming route and join coordinates for the replacement path. Invalidate completion identities before any replacement work runs and signal in-flight work to stop. Physical cancellation can be cooperative.

Give each additional branch its own firing identity and snapshot of the host's available inputs. Use a local `boundary_end` because a normal `end_event` owns the process result and an ordinary AND join would wait even if the event never fired. Validate each side branch as a closed subgraph with its own join obligations. Propagate execution errors under existing scope policies. Hold a pending normal result until all side branches in the scope finish. A scope terminal such as cancellation still stops all branches. Charge all branches against the existing shared task budget.

### Order events and outstanding replies in one durable transition

Stage the next graph state from a validated snapshot. Honor cancellation, enclosing deadlines and ownership first. Serialize against accepted replies for the affected request in the same store transaction as checkpointing. If a reply won while an interrupt was being prepared, discard the losing proposal and consume the answer before reconsidering the trigger. Keep unrelated replies intact. Remove interrupted requests from the outstanding set, reject stale JSON and multipart submissions and use existing post-commit notification paths.

Check due timers before evaluating condition changes for still-active hosts, with stable ordering from the [runtime delta](specs/process-runtime/spec.md). Serialize unrelated completions by their committed order. For errors, evaluate ordered filters on the host's final sanitized outcome before ordinary unhandled propagation. Do not turn transport retries, store errors or external cancellation into modeled errors. Keep interrupted HTTP and AI invocation evidence associated with its original activation. Suppress successor dispatch and new attempts for closed calls, reconcile late generated objects with existing ownership rules and never assume cancellation undoes a submission.

### Reuse existing wake and recovery machinery

Persist each due instant once. Include the earliest boundary across child scopes in wake selection alongside pauses and deadlines. While work is in flight the scheduler must select on that instant even when every permit is occupied. When idle with a timer, use the existing `waiting` state and `wake_at_ms` while retaining request records. A reply can still wake the instance early. Use `waiting-for-input` with no clock wake only when input is the sole remaining trigger. PostgreSQL reconciliation can then reuse its timed wake path. Avoid a timer service, API graph execution or a database session held during waits.

Version the checkpoint representation for event-enabled graphs. Validate attachment ownership, typed observations, live branch identities, firing counts, pending normal result, closed activations and due instants before dispatch. Preserve the existing representation for graphs without events. Direct Rust stepping must share transition validation and expose scheduled wake information. Use controlled time in tests so recovery and ties do not depend on sleeps.

## Risks / Trade-offs

- **Overlapping inputs and interrupts** → Test both commit orders under concurrent writes, rollback, restart and stale ownership. Check the request API and stored attachments as well as the selected route.
- **Branch growth** → Preserve existing deadlines and cycle checks, index only referenced outputs, discard closed subscriptions and exercise repeated notifications under bounded concurrency.
- **Lost external responses** → Preserve the HTTP and AI reservation and no-replay invariants. A handler describes business continuation, with no guarantee of reversing an earlier external effect.
- **Older workers** → Require explicit checkpoint compatibility checks and versioned rollouts. A worker missing event support must never resume a partially understood graph.

## Migration Plan

Existing applications require no source migration. Retain the ordinary `on` handlers and build a fresh process version when adopting events. Use existing wake and request storage. Verify local and PostgreSQL schema compatibility and old checkpoints before rollout. Deploy compatible workers before admitting the new version. On rollback, direct new starts to the previous version and drain or retain compatible workers for existing event-bearing instances. Never downgrade an active checkpoint or discard pending requests.

## Illustrative example

A parallel branch publishes `application_status.withdrawn` while an input request is open. The peer declaration names the host and the condition.

```bl
boundary_condition application_withdrawn {
    attached_to await_documents;
    when application_status.withdrawn;
    interrupting true;
}
```

The process selects the ordinary route and the interrupting route separately.

```bl
flow await_documents -> review_documents;
flow await_documents.application_withdrawn -> cancel_application;
```
