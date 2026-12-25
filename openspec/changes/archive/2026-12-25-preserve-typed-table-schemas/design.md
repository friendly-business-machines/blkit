# Design

## Context

`codegen/mod.rs::rust_type` lowers every declared table to `blkit_core::Table`. That type stores dynamic columns and cells. The current generated checks use the declared record schema to validate and decode data. The wire format preserves column order even for an empty table.

## Goals / Non-Goals

Preserve row identity at typed interfaces while using the existing table engine for dynamic operations. Retain typed and dynamic null rules, the column-and-rows wire format and current cross-schema operations. No new query language or duplicate table engine.

## Decisions

### Carry a checked schema marker

Add an opaque generic table wrapper around the existing table. Generated row records provide the schema used by checked conversion and deserialization. Keep the inner table private, expose read-only access and require checked construction from raw data. Serialize the existing table representation. A type alias alone cannot distinguish row types and a vector of row records loses empty column metadata.

Validate nested native cells as well as serialized data, including temporal and enum values with similar JSON representations. Share schema decoding with request processing. Avoid repeated decoding of values already typed for the same row. Preserve native cell semantics and precision.

### Lower expressions at their declared boundaries

Apply the generic mapping recursively in generated inputs, outputs, records, collections, knowledge and process payloads. Keep expression intermediates dynamic where operations change column sets. Project to the raw table explicitly for operators, then construct the checked target at the typed boundary. Cover both expression specialization and typed emission, including collection elements. Matching typed handoffs carry the wrapper directly.

### Verify both sides of the Rust interface

Compile a working standalone consumer before introducing one incompatible call. Assert the diagnostic points to that call and distinguishes the two row types. Test distinct declarations with identical fields as well as incompatible layouts. Run a generated process with a reply, child, checkpoint and resumed table consumer.

## Risks / Trade-offs

- Recursive container schemas and exact decimal cells require existing representation-aware decoders. Exercise empty and nested cases and invalid raw cells.
- Several current fixtures build dynamic tables directly. Update consumers with checked construction and move invalid cases to the boundary that now rejects them, retaining each assertion.
- Recheck code generation against the two earlier changes after integration.
