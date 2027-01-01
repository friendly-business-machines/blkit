# user-documentation Specification

## Purpose

Help people deliver their own BLKit applications by guiding them from a business rule to a running, tested and deployed project through reproducible examples.

## Requirements

### Requirement: User site navigation
The documentation SHALL provide a user-facing site organized around building and operating BLKit applications, with a starting point in the README, a guided first run, task guides, reference material and an examples index.

#### Scenario: Choose an example by problem
- **WHEN** a reader visits the examples index
- **THEN** they can identify each of the eleven business problems, the BLKit techniques it demonstrates and its prerequisites, open the full guide and follow links to related user guides

#### Scenario: Browse the built site
- **WHEN** a reader follows internal links on a narrow or wide screen
- **THEN** the destination pages and headings resolve, navigation remains usable, and the reader can access complete code, tables and commands without page-wide horizontal scrolling

### Requirement: Deliver a project
The site SHALL teach how to install the available CLI, create a project, model decisions and processes, test and debug changes, choose a build target, deploy it and inspect running instances.

#### Scenario: First successful run
- **WHEN** a reader follows the quickstart from the listed prerequisites in a clean directory
- **THEN** they can initialize, transpile, build and start a local application, submit input, poll the returned instance ID and verify a documented result
- **AND** they can change one rule, rebuild and demonstrate the changed result on a new instance

#### Scenario: Locate an error
- **WHEN** the reader follows troubleshooting examples for an incompatible binding, malformed API input and a valid business rejection
- **THEN** each shows where the outcome is reported, what it means and how to fix or handle it

#### Scenario: Choose a deployment
- **WHEN** the reader compares library, local combined, remote combined and separate API and worker deployments
- **THEN** the guide identifies the generated artifacts, supported persistence options, configuration, access boundaries and verification steps for each
- **AND** a remote walkthrough covers database preparation, matching workers to process identities, observing progress, handling interrupted work and rolling out a new version

### Requirement: Reproducible business guides
Each business guide SHALL present a complete locally runnable project using synthetic data and explicit illustrative rules. Each SHALL explain the business question, rule precedence, typed inputs and outputs, control flow, data bindings, external responsibilities and how the reader can adapt the solution.

#### Scenario: Run any guide independently
- **WHEN** a reader starts with the documented common prerequisites and chooses any guide
- **THEN** the page supplies the file layout, complete project sources and configuration, commands, sample HTTP exchanges and expected results without requiring another example, external business services or cloud credentials
- **AND** a worked trace connects each decision and intermediate value to the final outcome

#### Scenario: Test and change a policy
- **WHEN** the reader runs the guide's test matrix
- **THEN** they can check a normal case, a rule boundary, an alternate business outcome and invalid input against stated expectations
- **AND** a troubleshooting note and a rule-change exercise show how to diagnose a discrepancy and verify the revised outcome

#### Scenario: Answer a request
- **WHEN** a guide pauses for human input
- **THEN** it shows how to discover the outstanding request, use the returned instance and request IDs, submit a typed reply and poll for the next state
- **AND** it distinguishes acceptance of a request or reply from completion of the process

### Requirement: Worked business decisions and workflows
The site SHALL include a dedicated end-to-end guide for each of the following processes with observable results for the listed policy choices.

#### Scenario: Course admission
- **WHEN** a reader varies prerequisites, score and available seats
- **THEN** the guide traces automatic admission, reviewer acceptance and refusal, rejection and waitlisting, including the exact score cutoffs and the effect of a full course

#### Scenario: Shipping rate calculator
- **WHEN** parcel dimensions, actual weight, destination zone or service change
- **THEN** the reader can reproduce dimensional and billable weight, rounding, base charge, weight charge, surcharges and total, and distinguish an unsupported shipment from invalid input

#### Scenario: SaaS subscription pricing engine
- **WHEN** a customer adds seats part way through a billing period and usage crosses a tier
- **THEN** the reader can reconcile the selected plan, included seats and usage, prorated additions, progressive charges, rounding and total against an itemized bill at and beyond tier boundaries

#### Scenario: Invoice processing workflow
- **WHEN** a supplier invoice is compared with purchase order, receipt and duplicate information
- **THEN** the guide shows an exact match, a duplicate, differences at and beyond tolerance and both outcomes of a reviewer decision, identifying which cases can proceed to payment

#### Scenario: Employee onboarding
- **WHEN** HR and IT respond to their independent requests in either order
- **THEN** the reader can observe the remaining request after the first reply, resume after a restart and verify that readiness depends on both replies and the stated role or equipment requirements

#### Scenario: Insurance claim assessment
- **WHEN** the reader varies incident date, coverage, evidence and loss amount
- **THEN** the guide traces coverage boundaries, an exclusion, missing evidence and its resolution, a loss at the deductible and a capped assessment with an itemized calculation

#### Scenario: Customer discount eligibility
- **WHEN** customer status, qualifying subtotal, excluded items and competing promotions vary
- **THEN** the reader can explain threshold eligibility, which offer wins or combines, any cap, the reason for no discount and the resulting amount due

#### Scenario: Product return and refund
- **WHEN** the reader varies elapsed days, quantity, prior refunds and inspection outcome
- **THEN** the guide shows the last eligible day and the next day, accepted and rejected inspections and a partial refund limited to the remaining refundable amount
- **AND** it distinguishes authorization to return an item, the calculated refund and actual disbursement by an external system

#### Scenario: Order fulfillment process
- **WHEN** a reader varies payment authorization, available stock and permission to split a shipment
- **THEN** the guide traces a payment hold, full allocation, partial allocation with backorders and an order held for complete stock
- **AND** the reader can reconcile ordered, allocated and outstanding quantities for each line and identify when the warehouse may dispatch

#### Scenario: Employee expense approval
- **WHEN** a reader submits an expense report with a missing receipt, an excluded item or a total near the approval threshold
- **THEN** the guide traces a correction request, the eligible amount, manager review and conditional finance review, including refusal at each stage
- **AND** the reader can distinguish an approved amount from reimbursement by payroll

#### Scenario: Australian personal income tax calculator
- **WHEN** a reader supplies annual taxable income in whole Australian dollars for a full-year Australian tax resident entitled to the full tax-free threshold
- **THEN** the guide identifies the income year, cites the Australian Taxation Office rate schedule and shows the income, rate and tax in each band and the total basic income tax
- **AND** the reader can verify the tax-free threshold and every rate change, compare the same income across two years and identify unsupported inputs
- **AND** the result states that it excludes offsets, Medicare levy and surcharge, study loan repayments and withholding, so it cannot determine a refund or balance owing

### Requirement: Authors can learn inference offline
The user site SHALL show how to run inference with typed values alone and with an explicitly selected file. The examples SHALL cover typed results, a generated report, a deterministic review rule, failure paths and offline cases. Explain disclosure of bound data, the limits of structural checks, worker storage permissions and potential billing on uncertain outcomes.

#### Scenario: First run without an account
- **WHEN** a reader follows either example on a machine with the BLKit toolchain and dependencies
- **THEN** success and refusal cases run without a provider account, local model, GPU or paid service

### Requirement: Operators can select and verify a standard inference backend
The user guide SHALL cover all four backends, approved custom OpenAI endpoints, protocol selection, configuration by service, credential scope, supported input types, data disclosure, costs and error routes. Publish separate simulator and optional live results with provider, API, model and verification scope. Demonstrate one unchanged process under two configurations without requiring a live run. Explain that an OpenAI-compatible endpoint must support the selected protocol, structured output and required attachment formats. Document how to isolate credentials and avoid silent fallback.

#### Scenario: No provider subscription
- **WHEN** a reader follows the guide without credentials or a local model
- **THEN** the offline example works and the reader can distinguish simulated coverage from live evidence

### Requirement: Operators can deploy enterprise inference with scoped identities
The site SHALL describe resource and model selection, network boundaries, minimum permissions, credential rotation, supported input modes, common diagnostics and live verification limits for Azure OpenAI and Bedrock. Keep the offline walkthrough independent of cloud accounts.

#### Scenario: Security review
- **WHEN** an operator evaluates either backend
- **THEN** they can identify the data leaving the worker, the destination, required access, the difference between configured and verified support and the steps to disable the integration

### Requirement: Authors can choose and test attached events

The reference and user guide SHALL explain qualified flow sources, attachment lifetimes, interrupting and non-interrupting conditions and timers, typed error filters and fallback order. Provide runnable offline examples of a condition triggered by a concurrent producer, a one-shot timer that leaves its host active and a filtered error. Explain pending sibling values, rearming, joins, reply races, durable wake-ups, retry and external effect limits, invalidated requests and compatibility with existing outcome routes.

#### Scenario: Choosing a trigger

- **WHEN** an author needs to react to a change before an activity finishes
- **THEN** the guide shows how to attach a condition and route it with `flow <activity>.<event> -> <target>;` and explains when to use a gateway, a timer or an error filter instead

#### Scenario: Reproducible examples

- **WHEN** a reader follows the documented examples
- **THEN** they can verify interruption, a continuing activity and a handled error using local execution with no live provider
