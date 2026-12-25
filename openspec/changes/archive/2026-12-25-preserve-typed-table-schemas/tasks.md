# Tasks

## 1. Typed table construction and Rust calls

- [x] 1.1 Add a positive generated Rust consumer and a failing type-substitution test using the shared disposable Cargo helper. Verify the diagnostic points at the wrong row argument, including two records with identical fields. Introduce the opaque typed table and checked row conversion with tests for invalid native cells, JSON, decimals, empty and ordered schemas.
- [x] 1.2 Generate schema implementations and typed inputs, results, nested fields, collection elements and knowledge arguments. Run the consumer and one handwritten graph early. Test multi-output decisions, invalid unused nested fields, nullability and valid recursive containers. Update the direct Rust example and compile it.
- [x] 1.3 Preserve declared types through constructors, projections, sorted lists of tables, nested cells, union, join and aggregation. Run generated cases for mixed schemas, exact decimals and temporal checks. Retain existing invalid-data assertions at checked construction or evaluation as appropriate.

## 2. Workflow integration

- [x] 2.1 Carry typed tables through state, start and reply ports, subprocess calls, joins and end bindings. Compile and execute a parent and child with a request and inspect generated transfers for accidental JSON conversion.
- [x] 2.2 Round-trip committed tables across local restart and worker handoff. Test invalid cells and misplaced payloads before dispatch, unchanged progress and no replay. Update internal consumers and verify the documented columns and rows representation.

## 3. Integration and independent review

- [x] 3.1 Run the compiler, generated-consumer, lint, local workspace and applicable Rust tooling checks serially. Record commands, results and baseline comparisons. After review fixes and rebase, require the full single-threaded container suite to pass on the integrated change before marking this task complete.
- [x] 3.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep findings blind. The parent checks each finding and disagreement against source and rules, records decisions with reasons, fixes accepted issues and reruns affected checks. Check off only after all four reviews, decisions, fixes and reruns are complete.
