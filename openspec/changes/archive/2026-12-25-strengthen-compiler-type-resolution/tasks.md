# Tasks

## 1. Source types and finite layouts

- [x] 1.1 Add failing standalone and multi-file tests for task, decision, process and peer names in type positions, including nested `f64` and bare `DictionaryEntry`. Separate the type set from declaration names and enforce arity. Check source locations, no emitted Rust on invalid input, and successful cross-file record references.
- [x] 1.2 Reject direct and indirect entry and nullable layout cycles. Test both invalid forms alongside a generated finite recursive list of entries, including serialization and deserialization.
- [x] 1.3 Isolate generated support names from user declarations. Compile and run a consumer with a `Result` record, helper-like identifiers and quoted fields. Verify serialized field names. Update the domain type guidance in docs/reference.md with checked examples.

## 2. Knowledge definitions

- [x] 2.1 Reproduce the recursive table output abort in a bounded CLI subprocess. Share exhaustive call traversal between dependency and cycle checks. Require a diagnostic for direct and indirect cycles through column and aggregate outputs and verify an acyclic counterpart.
- [x] 2.2 Resolve and type captures at the definition. Compile and run a decision reading a captured Number plus one, and compare loop shadowing with a renamed-local control. Check nested calls, parameter shadowing, context locals, captured node dependencies and argument evaluation.
- [x] 2.3 Document capture semantics and compile the example. Exercise the same decision in a generated process, asserting the business result when loop values differ from the captured amount.

## 3. Integration and independent review

- [x] 3.1 Run the compiler, generated-consumer, lint, local workspace and applicable Rust tooling checks serially. Record commands, results and baseline comparisons. After review fixes and rebase, require the full single-threaded container suite to pass on the integrated change before marking this task complete.
- [x] 3.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep findings blind. The parent checks each finding and disagreement against source and rules, records decisions with reasons, fixes accepted issues and reruns affected checks. Check off only after all four reviews, decisions, fixes and reruns are complete.
