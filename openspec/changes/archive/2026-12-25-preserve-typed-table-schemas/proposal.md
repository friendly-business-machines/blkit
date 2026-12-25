# Proposal

## Why

The language distinguishes `Table<Order>` from `Table<Flag>` but the generated Rust signatures use the same untyped table. A Rust caller can therefore pass the wrong schema and find out only during evaluation.

## What Changes

- Preserve the declared row type in public Rust signatures, record and collection fields, and process data, including results of table transformations.
- Validate raw tables when constructing a typed value, including nested values. Keep column order, nullable cells, empty schemas and exact decimals.
- Keep dynamic operations available for expressions whose schema is established at evaluation time.

## Capabilities

### New Capabilities

### Modified Capabilities

- `business-language-tables` adds schema-specific Rust types and checked construction for declared tables.
- `process-runtime` requires the row type to survive generated process handoffs and recovery.

## Impact

Core table support, generated Rust consumers, process state and fixtures change. The existing tabular wire representation and supported cross-schema operations remain intact.
