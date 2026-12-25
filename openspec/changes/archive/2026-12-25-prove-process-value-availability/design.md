# Design

## Context

`semantic/graph.rs` computes dominators and checks whether candidate sources belong to distinct XOR alternatives. A node dominates itself, and distinct alternatives can still miss a path. Subprocess exception checks currently cover bindings separately from conditions. Generated code reads optional slots from the active route.

## Goals / Non-Goals

Prove availability structurally before emission while retaining valid current paths and per-activation runtime checks. Keep predicate values dynamic. Do not try to prove arbitrary predicates equivalent or make new language constructs.

## Decisions

### Track where a value becomes available

Use one graph analysis for explicit bindings and expression references from `graph::route_expression`. Distinguish entry to a node, evaluation of the loop condition and outgoing results. Evaluate pre-check initializers and batch sources against incoming values. Add the initialized or completed result for loop checks. Mark only the success edge of a child call as producing its normal output. Clear stale values when a new visit supersedes an old one.

### Prove coverage and exclusivity independently

For a required input, track whether zero, one or several candidate values can be present at the point of use. Propagate possible values over incoming edges with a finite worklist, distinguishing alternatives and respecting the existing split and join rules. Reject a reachable empty or ambiguous choice. Checking the number of outgoing branches alone misses nested bypasses and miscounts branches that terminate early.

Treat individual join inputs on their matching incoming edges. For AND and OR convergence, account for selected branches and retain only guaranteed common values and the join output. Treat nullable presence independently from the value. Iterate through back edges to convergence, including the first visit. Preserve source diagnostics with the consumer and missing input or reference.

## Risks / Trade-offs

- Enumerating all control paths could grow exponentially. Use finite facts per consumer and a visited set or fixed point over graph edges. Include a cycle and nested split test.
- Rejecting every read reachable from an exceptional edge would also reject a later successful call. Test clearing and regeneration on distinct visits.
- Coordinate after the compiler resolution change. Recheck the shared expression and diagnostic paths after rebasing.
