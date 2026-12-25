# Tasks

## 1. Expression availability

- [x] 1.1 Reproduce self-reads in a pre-check initializer and a batch source. Model the entry and result phases separately. Require source diagnostics and no Rust output, and execute valid pre-check and post-check reads including the zero-iteration path.
- [x] 1.2 Propagate success and exceptional child facts to bindings and expression reads. Test guards, loop inputs and batch expressions following each exceptional outcome, including intermediate nodes. Run valid successful and handled child flows in generated Rust.

## 2. Path coverage

- [x] 2.1 Add failing three-way XOR and nested bypass cases. Check coverage and ambiguity for each required input reaching a task, wait, child or end. Test full coverage, early terminal branches, missing fallback bindings and present nulls.
- [x] 2.2 Account for split selection, join inputs and re-entry in the finite analysis. Exercise AND, OR, XOR and a deadline-bounded cycle, checking the current visit's outputs and rejection of stale route values. Verify termination on cyclic input.
- [x] 2.3 Verify multi-file diagnostics point at the responsible input or expression. Document the validation rules in docs/reference.md, compile representative alternatives and assert each continuing branch returns the expected value.

## 3. Integration and independent review

- [x] 3.1 Run the compiler, generated-consumer, lint, local workspace and applicable Rust tooling checks serially. Record commands, results and baseline comparisons. After review fixes and rebase, require the full single-threaded container suite to pass on the integrated change before marking this task complete.
- [x] 3.2 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep findings blind. The parent checks each finding and disagreement against source and rules, records decisions with reasons, fixes accepted issues and reruns affected checks. Check off only after all four reviews, decisions, fixes and reruns are complete.
