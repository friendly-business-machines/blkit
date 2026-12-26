# Design

## Context

The CLI currently delegates project commands to the transpiler and leaves building to the user. `crates/blkit-cli/tests/support/user_guides.rs` demonstrates typed cases, bounded polling, replies and outcome comparisons through a generated application. That code is a repository test harness with disposable fixtures and assertions that panic. Project authors need a distributable command with stable diagnostics and isolated runs.

Apply `add-http-request-node` first. It owns the development suffixes, `blkit run --mock`, fixture syntax, invocation tracking and isolated local runner. This change adds the case language and orchestration. Both proposals start from the same base and use distinct delta requirements.

## Goals / Non-Goals

**Goals**

- Let authors run named scenarios against the code they intend to ship, including programs without external services.
- Make business rejections, reply order, exact results, retries and absence of a provider call directly testable.
- Fail closed on invalid tests, absent fixtures and infrastructure failures. Make reruns independent of order.

**Non-goals**

- Live provider tests, production traffic playback, a remote deployment, a second execution engine, Rust code in test files or a general-purpose assertion language.
- Arbitrary time travel, nested request selectors, attachment uploads, deliberately invalid client payloads and concurrent suite execution. Exercise these separately in integration tests.

## Decisions

### 1. Use named examples in standalone test files

Use the same namespace and version headers as the application. Test files may define multiple cases. The first example exercises `examples/input_request.bl` with no HTTP service. Save it as `tests/approval.test.bl` in a project containing that example.

```bl
namespace demo;
version "1.0";

test approve_order {
  process approval;
  input {}
  reply review { approved: true }
  expect completed true;
}
```

The following `tests/shipping.test.bl` exercises the shipping process and fixture defined in the HTTP proposal.

```bl
namespace shipping;
version "1";

test carrier_retry {
  process quote_parcel;
  use_mock "mocks/carrier.mock.bl";
  input { postcode: "0800", weight: 4.2 }
  expect completed { amount: 16, currency: "AUD" };
  expect calls shipping_quote 3;
}

test unsupported_destination {
  process quote_parcel;
  use_mock "mocks/carrier.mock.bl";
  input { postcode: "9999", weight: 4.2 }
  expect business_error carrier_unavailable;
  expect calls shipping_quote 1;
}
```

Parse the test grammar separately using existing source tokens and spans. A case contains one process name, zero or more fixture selections, one input object, ordered replies, one terminal expectation and optional unique call counts. Allow an optional positive `timeout "10s";` before input, default 30 seconds. Reject invalid durations. Scalar statements end in semicolons. A closing brace ends an input or reply. Use the normal literal forms for Boolean, String, Number, null, list and dictionary values, checked recursively against the actual application type. Reject unsupported literal forms with a located diagnostic. Compare decimals by value, lists in order and dictionaries by exact keys and typed values. The quoted string "16.00" in a provider JSON response becomes the Number value 16 in the assertion.

Use `expect completed VALUE;` for a process with a single output value or a record for multiple output ports. Check against the possible normal end shapes. Require an exact match to at least one whole shape. Also support `expect business_error NAME;`, `expect cancelled NAME;`, `expect terminated NAME;` and `expect failed;`. The first three target named process outcomes. Runtime failure is distinct from a runner timeout, invalid fixture, launch failure or invalid test. Never mark those test errors as an expected application failure.

### 2. Discover and validate before execution

Reuse application discovery to load the production declarations once. Discover only test files through the separate development path. Resolve test targets within the declared namespace and version. Keep test names unique across the project to make `--case` unambiguous. Resolve each fixture relative to its case file, ensure its canonical path is within the project and among discoverable mock files, and reject duplicates after resolution. Validate only explicitly selected fixture files for a given case. Allow alternate fixture sets for the same inputs across cases. A case with no selections sees an empty fixture set.

Validate every test before filtering execution, so a typo does not hide a broken suite. Report source locations using the same diagnostics as `transpile`. Avoid silently treating a missing suite as success. Keep `blkit test` separate from `transpile` so normal builds do not depend on the test parser, project fixtures or runner.

### 3. Compile once and run a fresh instance per case

Use the same generated Rust definitions and configured BLKit release as the project. Build one separate local test binary via Cargo for the invocation, independent of the deployment target. Keep its generated sources and lockfile in disposable storage, using the normal Cargo cache and target conventions. Do not modify `.blkit`, the deployment manifest or dependency pins. No remote database, cloud store, credentials or provider configuration is required. Cargo may still need access to Rust dependencies.

Run cases serially. Give each a fresh local store, fixture selection, in-memory request history, invocation counters and application instance. Never construct a live business transport. Invoke the ordinary start, poll and reply operations against the local runtime. Keep a bounded deadline on each wait and each I/O operation. Stop and reap the runner and dispose of temporary case data on failure, timeout and normal exit. A case deadline is measured from case launch, independently of suite compilation and any process deadline. Avoid unbounded waits on a stalled child.

Use a test-only lookup from the compiled activation to the outstanding request ID. Public request metadata currently exposes IDs, prompts and schemas. Prompt text alone can be ambiguous. Resolve a root peer and its current request ID together without changing the public payload. Submit through normal typed reply validation and wait for that request to close before consuming the next step. If a request remains pending, report the peer and state. A concurrent request may appear earlier than the one the case is answering.

### 4. Make results explainable

The mock engine records an invocation at the transport boundary, even on an attempted send that times out. Count all such attempts to a declared peer across activations in the case, including nested calls in the same scope. Never count a scheduled retry before it is sent. Fail on a fixture error even if a handler could otherwise produce the expected result. Check counts after execution settles. A count of zero lets authors detect unintended provider calls.

For a mismatch report the project-relative file, case, line, assertion category and differing field or expected and observed counts. Keep raw business data, request bodies, URLs and secrets out of errors. Emit stable output in file and declaration order. A run with two cases could print the following.

```text
PASS carrier_retry
FAIL unsupported_destination
1 passed, 1 failed, 2 selected
```

Keep diagnostics on stderr. Return a nonzero exit code for any failed case or suite failure. Continue after independent assertion failures. Disallow unsupported options before invoking Cargo. Provide help and completions through the existing CLI definition.

## Risks / Trade-offs

- A mock can drift from the provider contract. Pass mock responses through the real decoder, retain separate HTTPS integration tests and document the limits of an offline pass.
- Runtime internals can change. Reuse the generated worker and keep any inspection access test-only. Avoid exporting a second status protocol.
- Slow machines can expose scheduling races. Await observable requests and outcomes with explicit bounds and test deadlines against controlled fixtures.
- Running a generated binary costs a build. Reuse its compiled code within the suite while retaining a separate database and mock state for every case.

## Migration Plan

Ship the CLI after the shared mock runner is available. Introduce the suite with one existing process example. Verify a deliberate failure in local automation before enabling it as a required check. Removing test files or the test command from automation leaves deployed applications unchanged.
