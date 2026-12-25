# Design

## Context

The README introduces local execution. `docs/reference.md` mixes language details, HTTP examples and deployment instructions, and existing tests check parts of it. `examples/` contains focused language examples. Zensical is installed in the development container. There is no dedicated user site or collection of complete business projects.

## Goals / Non-Goals

**Goals**

- Let application authors choose a problem, predict the result, run it locally and explain why the result changes when a rule changes.
- Give operators an explicit path from that local application to the right deployment model.
- Keep the runnable project on each page verifiable against the current checkout.

**Non-goals**

- Changing BLKit semantics, providing individual tax advice, integrating with external vendors, publishing a public site or choosing a hosting service.
- Moving contributor guides into the user navigation or maintaining a second exhaustive language reference.

## Decisions

### Separate the site from contributor material

Use root `zensical.toml`, `docs/users/` as the source directory and ignored `site/` output. Limiting the source tree keeps developer notes out of the built site and its search results. Keep the existing reference paths and tests intact. Link the README to the user start page and document local preview and a clean build outside the user navigation. Record the tested Zensical version and installation command. Use the [clean strict build](https://zensical.org/docs/usage/build/) and [link validation settings](https://zensical.org/docs/setup/validation/), then check the rendered internal links and anchors.

Use a short home page with two clear routes, starting a project and finding an example. Group the remaining pages by user task.

| Section | Reader's outcome |
| --- | --- |
| Start | Install from this checkout, initialize a directory, run a local process and verify a change. |
| Model | Turn rules into named types, decisions and tables. Read a process diagram and distinguish routing with `flow` from transferring values with `bind`. |
| Test and diagnose | Trace a case, interpret compiler locations, validate JSON at the API boundary, answer requests and inspect business outcomes and failed instances. |
| Build and operate | Choose a target, package it with matching runtime sources, configure persistence, start the required processes and verify a rollout. |
| Examples | Pick by business problem, rule technique or human interaction. Follow a self-contained case and adapt it. |
| Reference | Look up manifest settings, commands, port types, JSON encodings, endpoint paths and statuses used by the guides. |

### Teach the whole delivery cycle

Use the checkout CLI and matching runtime while BLKit is unreleased. Start with `blkit init`, identify the files to edit and track, explain generated files and lockfiles, then run `blkit transpile` and build the generated manifest. Explain how to locate binaries with and without `CARGO_TARGET_DIR`. Rebuild after editing a source rule and compare two runs.

Keep the first run on loopback using local persistence. Describe where state and attachments live, how to stop and restart, and why an unauthenticated endpoint needs protection. Follow one project into remote operation. Cover the generated crate, combined API and worker, separate processes and API-only responsibilities. Show the relevant manifest and command differences, PostgreSQL setup and roles, TLS, access controls, attachment storage and placeholders for secrets. Verify an instance end to end. Include a checklist for worker identity and version changes, outstanding work, retries, duplicate side effects, cancellation and recovery.

### Make each example a small, inspectable project

Start with the business question, inputs, assumed source of each fact, rules in priority order and predicted answer. Show a diagram with a text explanation, typed declarations and a complete file tree. Explain each important branch and binding alongside a trace of one case. Use a repeatable local setup with distinct project names and databases, replacing any starter source. Supply runnable commands, JSON, expected HTTP statuses and relevant response fields. End with a case matrix, common mistake, exercise and answer. Shared setup pages can explain prerequisites once.

Use actual IDs from responses. After a start returns 202, poll the instance until a relevant state appears. For human steps, select by prompt and schema, use the outstanding request ID, post the reply, and poll again. Show how to correct a bad reply. Keep business rejections distinct from malformed input, compiler errors and operational failures. For money, declare the currency, scale and rounding point, show the arithmetic and use BLKit's documented decimal representation on the wire.

### Anchor the eleven guides in worked cases

Use illustrative policies for the business workflows. For the tax calculator, pin each schedule to its income year and cite the official rates alongside the calculation. Use only synthetic records. Treat inventory, duplicate checks, existing credits and similar facts as input snapshots. Explain where the calling application must enforce consistency and perform external actions.

| Guide | Worked case and variations |
| --- | --- |
| Course admission | Check prerequisites before scores. Below 65 decline, from 65 to below 80 request review, from 80 qualify directly. A qualifying applicant with no seats goes on the waitlist. Try both replies and a high score with missing prerequisites. Explain who reserves a seat. |
| Shipping rate calculator | For a 40 × 30 × 25 cm parcel, divide by 5,000 cm³/kg to get 6 kg. Round the larger of this and 4.2 kg up to whole kg. With a zone and service base of 5.00, 1.50 per kg and a remote fee of 2.00, the quote is 16.00. Change service, cross an integer weight, exceed a size limit and try an invalid dimension. |
| SaaS subscription pricing engine | A 40.00 plan includes five seats and 1,000 units. Two additional seats at 10.00 each for 15 of 30 days cost 10.00. At 1,700 units, the next 500 at 0.02 and remaining 200 at 0.01 add 12.00, for 62.00 total. Compare another plan, exact tier edges and fractional proration. |
| Invoice processing workflow | Check supplier and invoice identity before matching order price, quantity and receipt. Compare 100.00 expected with 100.50 and 100.51 at an inclusive 0.50 tolerance. Route exceptions to review, recover from an invalid reply and show approval or refusal. A duplicate must never become payable. |
| Employee onboarding | Determine equipment from role and work location. Obtain independent HR paperwork and IT readiness replies. Answer in either order, restart on the same database after one reply and combine the results. Show why missing equipment blocks readiness. Account creation belongs to IT. |
| Insurance claim assessment | Compare the incident with the coverage period and exclusions, then request missing evidence. Subtract a 500.00 deductible from an eligible 3,000.00 loss, floor at zero and cap at 2,000.00. Show both date endpoints, an excluded event, evidence refused and a zero assessment. |
| Customer discount eligibility | Of 140.00 in goods, exclude 20.00. At a qualifying subtotal of at least 100.00 compare a 10% member offer capped at 15.00 with an eligible 8.00 coupon. Take the larger once, leaving 128.00 due. Explain ties and test the cap, ineligible customers and an excluded item that would otherwise cross the threshold. |
| Product return and refund | Allow requests through day 30. Check remaining units and wait for inspection. Two eligible units at a net 30.00 each yield at most 45.00 if 45.00 of the original 90.00 has already been credited. Distinguish prior monetary credits from returned quantities. Test day 31, excess quantity and a failed inspection. Explain how a payment system prevents duplicate payouts. |
| Order fulfillment process | An authorized order requests three mugs and two notebooks. The stock snapshot contains two mugs and two notebooks. If split shipments are allowed, allocate four units and backorder one mug. Otherwise hold all five. Compare exact stock, no stock and failed payment authorization. Trace picking, packing and dispatch confirmation for allocated items. Explain who reserves inventory and prevents duplicate dispatch. |
| Employee expense approval | A report lists 180.00 for lodging, 70.00 for travel and a personal item of 15.00. Request the missing lodging receipt, exclude the personal item and reconcile 265.00 claimed with 250.00 eligible. A manager can approve 250.00. Increasing travel by 0.01 requires finance approval after the manager agrees. Show what happens if the receipt is unavailable or either reviewer declines. Leave payment to payroll. |
| Australian personal income tax calculator | Use the [ATO resident rates](https://www.ato.gov.au/tax-rates-and-codes/tax-rates-australian-residents) for 2026–27. At AUD 80,000 taxable income, the first 18,200 contributes zero, the next 26,800 at 15% contributes 4,020 and the remaining 35,000 at 30% contributes 10,500. Basic income tax is 14,520 before offsets and levies. Explain why multiplying the whole income by 30% gives the wrong answer. |

For the tax exercise, add the 2025–26 schedule as a separate version. At the same income the first taxable band uses 16%, giving 14,788 in total. Preserve the 2026–27 result. Use decimal arithmetic and test zero and one dollar below, at and above 18,200, 45,000, 135,000 and 190,000. Check expected totals independently using the ATO base amounts plus tax on the excess. Reject negative or fractional dollar inputs under the example's input contract. Flag unsupported years and residency cases explicitly. Show scope and exclusions beside the result.

### Verify the pages readers use

Keep a single complete copy of each manifest, source file and runnable request in clearly marked fenced blocks on its page. Extract those blocks into isolated temporary project directories for tests. Keep illustrative fragments separate. This avoids maintaining a second set of example programs. Check the rendered code against the extracted source so formatting cannot silently remove a line.

Reuse the generated-project test harness and `tools/test-support/cargo.rs`. Build the actual projects serially with the shared target and release fixture artifacts after use. Start local servers on isolated ports with fresh state. Use bounded polling and compare expected statuses and stable fields, ignoring dynamic IDs and timestamps. Exercise each case matrix, reply order and restart where specified. Check changed-rule examples against their stated predictions. Keep the Zensical build separate from Rust compilation so application users need no site tooling.

## Risks / Trade-offs

- Long tutorials can obscure the first successful run. Put the predicted result and section links first, and keep complete files easy to copy on narrow screens.
- Building all the examples can consume substantial disk space. Support selecting one guide during editing, reuse dependencies and run the full set serially for acceptance.
- Example policies can be mistaken for real entitlements or transactions. Label the assumptions next to the rules and identify the system responsible for each real-world action.
- CLI and deployment instructions can drift. Verify commands against the checkout, exercise the local path and cross-check remote configuration with existing deployment tests. Record any unverified external setup explicitly.
