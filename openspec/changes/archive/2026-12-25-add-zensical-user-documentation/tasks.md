# Tasks

## 1. Site and first local run

- [x] 1.1 Add a failing site check for missing entry points and broken local links. Configure Zensical, isolate the user pages, ignore output, link from the README and document installation, preview and build. Verify a clean strict build and confirm a deliberately broken test link is detected.
- [x] 1.2 Add a failing quickstart test that extracts the marked project files and requests. Reuse shared Cargo test support for isolated projects, bounded polling and cleanup. Verify the test detects missing source, a wrong expected result and a stalled instance.
- [x] 1.3 Write the quickstart from checkout installation through a changed rule. Run it in a clean directory, compare both results and confirm the automated test runs the displayed project.

## 2. Project delivery guides

- [x] 2.1 Explain project layout, source discovery, type declarations, decisions, tables, routing and bindings using the first project. Transpile the working example and reproduce and repair the documented binding error.
- [x] 2.2 Document CLI, manifest, HTTP payloads, polling, replies, status and troubleshooting. Test a malformed request, a typed input error, a business rejection and an invalid then corrected reply. Check the local and remote validation timing against the respective tests.
- [x] 2.3 Write the build target comparison and deployment walkthrough, including generated files, database setup, credentials, ingress, attachments, worker matching, rollout and recovery. Verify artifacts and commands against generated project and deployment tests and run the local restart check.

## 3. Worked projects

- [x] 3.1 Create the examples index with prerequisites and learning goals. Add a check for the shared guide structure, complete copyable files, requests, expected outcomes, trace, matrix, troubleshooting and exercise. Verify a fixture missing a required block fails and a complete one passes.
- [x] 3.2 Add course admission with the full guide structure and runnable cases. Check prerequisites, both score boundaries, capacity and both reviewer replies.
- [x] 3.3 Add the shipping rate calculator and runnable cases. Reconcile the itemized 16.00 example and test zone and service changes, weight rounding, invalid dimensions and unsupported shipments.
- [x] 3.4 Add the SaaS subscription pricing engine and runnable cases. Verify the 62.00 bill, alternative plan, included seats, exact usage tiers, proration and rounding.
- [x] 3.5 Add the invoice processing workflow and runnable cases. Test matching, duplicates, receipt discrepancies, both sides of the tolerance, a malformed reply and approval and refusal.
- [x] 3.6 Add employee onboarding and runnable cases. Exercise both HR and IT reply orders, restart between replies and verify readiness and blocked outcomes for different equipment needs.
- [x] 3.7 Add insurance claim assessment and runnable cases. Check dates, exclusions, missing evidence and both replies, the deductible boundary and the payout cap.
- [x] 3.8 Add customer discount eligibility and runnable cases. Verify qualifying subtotal, excluded items, membership, competing offers, ties, cap, no discount and final totals.
- [x] 3.9 Add product return and refund and runnable cases. Verify days 30 and 31, excess quantity, inspection outcomes and partial refunds with prior credits.
- [x] 3.10 Add the order fulfillment process and runnable cases. Reconcile every line and test payment holds, full and partial stock, split shipment rules, backorders and dispatch confirmation.
- [x] 3.11 Add employee expense approval and runnable cases. Test receipt correction, exclusions, eligible totals of 250.00 and 250.01, review order, refusal at each stage and the amount approved for reimbursement.
- [x] 3.12 Add the Australian personal income tax calculator with dated ATO sources, eligibility, exclusions and a band-by-band breakdown. Verify zero, each threshold and its neighbours, invalid inputs and unsupported cases. Check AUD 80,000 gives 14,520 for 2026–27 and 14,788 for 2025–26 after the versioning exercise.
- [x] 3.13 Exercise every guide independently from its page with the shared checks. Verify each includes invalid input and a tested policy edit, and compare the rendered source blocks with the files exercised by tests.

## 4. Integration and review

- [x] 4.1 Run `zensical build --clean --strict`, check built links and anchors and browse the quickstart, index and eleven guides at narrow and wide widths. Confirm no contributor pages or generated output enter the site sources.
- [x] 4.2 Run the documentation examples serially, `mise run lint`, `mise run test-local`, applicable generated tests and Rust tooling checks. Record results, timings and disk usage under the delivery workflow and resolve failures before review.
- [x] 4.3 Have four fresh independent reviewers assess the same completed diff read-only using `.agents/reviews/review-rust-project/SKILL.md`, `.agents/reviews/review-rust-microsoft/SKILL.md`, `.agents/reviews/review-rust-google/SKILL.md` and `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to each other's findings. The parent must adjudicate each finding and disagreement against the code and sources, record decisions and reasons, implement accepted fixes and re-verify affected work. Check off only after all four reviews, decisions, fixes and reruns are complete.
