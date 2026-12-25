# Proposal

## Why

The compiler can accept a three-way XOR with values bound on only two routes. It also accepts task results before initialization and child outputs along exceptional routes, leaving a worker to discover the missing data.

## What Changes

- Check that every reachable path into a consumer supplies the required value without ambiguity.
- Distinguish reads before a task executes from reads after it produces an output.
- Apply the same availability rules to route conditions, loop expressions, batch sources and bindings. Respect branch selection, joins, waits and outcome-specific edges.

## Capabilities

### New Capabilities

### Modified Capabilities

- `business-language` makes availability explicit at each phase of a process and for alternatives feeding the same port.

## Impact

The graph validator and diagnostics change for standalone and multi-file programs. Valid workflows keep their current scheduling, binding selection and evaluation order. Runtime guards still handle malformed stored state.
