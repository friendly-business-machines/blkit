# Proposal

## Why

A process named `f64` makes an undeclared type legal. A loop variable can also capture a task input in an inlined knowledge call, changing a business result even when Rust compiles successfully.

## What Changes

- Resolve types against built-ins and domain types alone, enforce constructor arity and detect by-value cycles through nullable and dictionary entry fields.
- Bind knowledge references at their definitions, carry their types into code generation and detect recursive calls inside table outputs.
- Keep generated Rust names distinct from source names so a record named `Result` can compile.

## Capabilities

### New Capabilities

### Modified Capabilities

- `business-language` gains explicit type namespace, finite layout and Rust name isolation requirements.
- `decision-models` specifies lexical capture and cycle checking across expression forms.

## Impact

The transpiler, source diagnostics, generated Rust and compiler tests change. Existing declarations retain their names at data boundaries. Previously accepted invalid programs get source errors.
