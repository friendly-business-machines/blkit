# Design

## Context

The declaration set in `semantic/mod.rs` includes peers and processes. Passing it to `semantic/types.rs::resolve` can let a Rust primitive through without a domain declaration. The knowledge dependency traversal in `semantic/decision.rs` skips named output expressions that `decision.rs::expr_calls` already visits. The generator expands knowledge bodies using only the parameter types and the Rust names visible to the caller.

## Goals / Non-Goals

Make source resolution and generated behavior agree across files, expressions and direct Rust consumers. Preserve legal shadowing and the existing distinction between typed and dynamic values. Keep the current language syntax and evaluation order.

## Decisions

### Separate declarations from types

Keep duplicate declaration checks across the scope. Build a shared type set for built-ins, records and enums before resolving any reference. Resolve generic arguments and constructor arity recursively for records, decisions, peers and requests. Preserve source positions through project diagnostics. A blacklist of Rust primitives would still allow other non-type declarations to leak through.

Follow layout edges through direct fields, nullable values and dictionary entries. Lists and dictionaries provide storage indirection. Keep the independent inline table schema cycle check. Qualify Rust support names and allocate generated helpers against authored identifiers, including record-specific helpers. Preserve source names in public data.

### Resolve captures before entering caller scopes

Use the same exhaustive expression traversal for knowledge dependencies and cycle detection, including table outputs, with lexical binding rules for call arguments and local declarations. Reject cycles before any recursive expansion. Keep the existing node dependency ordering.

Represent each braced knowledge definition's free references with the type and binding visible at its definition. Generate hygienic references to those bindings once they become available, including transitively captured node outputs. Type parameters and arguments in their own environments and evaluate arguments once. Reuse the existing typed expression generator. Extending the parameter environment with the caller's locals would still allow the shadowing defect.

## Risks / Trade-offs

- An overbroad collision rule could invalidate legal business names. Compile consumers with Rust support names and helper-like identifiers, including quoted fields.
- Captures in iterators, contexts and nested calls can alter ordering. Test a renamed-local control and a same-name case with different values and types.
- An aborting compiler can kill a test binary. Exercise recursive inputs in an isolated subprocess with bounded execution and require the expected source error.
