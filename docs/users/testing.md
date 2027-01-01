# Test a process before you ship

Capture a business rule in a named case. Give the process its starting data,
answer any requests and check the outcome. Run the same cases after each change
with `blkit test`. You can test a human decision or a carrier retry without
starting a server or contacting a provider.

## Check an approval

[Install the CLI](start.md#install-the-cli) and keep Rust and Cargo available.
From outside the BLKit checkout, create a project and a directory for its tests.

```sh
blkit init orders
cd orders
mkdir tests
```

Replace `main.bl` with the approval example from `examples/input_request.bl`.
The binding sends the reviewer's answer straight to the end event.

```bl
namespace demo;
version "1.0";

start_event start {}
input_request review {
  prompt "Approve this order?";
  output approved: Bool;
}
end_event done { input approved: Bool; }

process approval {
  flow start -> review;
  flow review -> done;
  bind review.approved -> done.approved;
}
```

Save the following case as `tests/approval.test.bl`. Use the same namespace and
version as the process. The start event has no fields, so supply `input {}`.
Name the request `review` in the reply and give its `approved` field a Boolean.
The process returns a single value, so check that value directly.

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

Run the suite from the project directory. Cargo may need to fetch dependencies
for the first build.

```sh
blkit test
```

The command exits with status zero and prints this report on stdout.

```text
PASS approve_order
1 passed, 0 failed, 1 selected
```

## Catch a regression

Simulate a disagreement between the process and the rule. In
`tests/approval.test.bl`, change `expect completed true;` to
`expect completed false;`. Keep the reviewer's answer unchanged.
Run just this case.

```sh
blkit test --case approve_order
```

The process completes successfully, but its result breaks the assertion.
The command exits nonzero and prints this report on stdout.

```text
FAIL approve_order
0 passed, 1 failed, 1 selected
```

Look on stderr for the case name, file and location of the failing assertion.
A mismatch can identify a field or an expected and observed call count
without printing the process payload. Here the reviewer approved the order,
so restore `expect completed true;` and repeat the command. Check for the
original passing report and exit status zero.

## Verify carrier retries and rejection

Use a **separate project** for this exercise. Follow
[Create a project](http.md#create-a-project) in the carrier guide to save
`blkit.toml`, `shipping.bl` and `tests/mocks/carrier.mock.bl`. You can skip
starting the offline service. Add `tests/shipping.test.bl` to that project.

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

Run both cases from the carrier project directory.

```sh
blkit test
```

Expect exit status zero and the following output.

```text
PASS carrier_retry
PASS unsupported_destination
2 passed, 0 failed, 2 selected
```

For `0800`, the carrier returns 503 twice, then a quote with status 200.
The response decoder converts the JSON string `"16.00"` to a Number equal
to `16`. Three calls prove the process retried twice. For `9999`, the
carrier rejects the parcel with 422. A single call and the named business
error prove the process stopped retrying on a definite rejection.

## Write your own cases

Give each test a unique name across the project. Put these steps in order
inside `test NAME { ... }`. Each input and reply ends at the closing brace.

| Step | What to supply |
| --- | --- |
| `process NAME;` | One process in the file's namespace and version. |
| `use_mock "path";` | One line per selected fixture. Omit for a case that makes no HTTP calls. |
| `timeout "10s";` | Optional positive case duration. The default is 30 seconds from case launch, independent of compilation and any process deadline. |
| `input { ... }` | All start fields, with values of the declared types. |
| `reply NAME { ... }` | One object per answer, in the order to submit them. Omit if there are no requests. |
| `expect completed VALUE;` | Exactly one outcome. Choose a completed value or one of the exceptional outcomes below. |
| `expect calls NAME COUNT;` | Optional exact count for each HTTP request peer you want to check. |

For concurrent requests, use the peer name in the root process. The runner
waits for that peer even if another prompt appears first. A missing or
ambiguous request fails the case, as does an unused reply.

For multiple output ports, expect a record containing every port. Match
all dictionary fields and keep lists in order. For an exceptional outcome, use
`expect business_error NAME;`, `expect cancelled NAME;` or
`expect terminated NAME;`. Use the terminal's declared name. Use
`expect failed;` for a process execution failure. A case timeout, broken
fixture or runner error always fails the test.

### Choose responses for each case

Each `use_mock` path starts in the test file's directory. Select each visible
`*.mock.bl` file at most once per case and keep it inside the project.
To try the same parcel with two different responses, write two cases with
identical inputs and select a different fixture in each. A case starts with
only its selected fixtures. If a send has no matching response, multiple
matches or an exhausted script, the case fails even if the process handles
the error. Use `expect calls shipping_quote 0;` to guard a branch that should
skip the carrier.

### Run the suite in automation

Use `blkit test ./orders` from the parent directory. BLKit checks every case
before applying the exact, case-sensitive `--case` filter. A typo in another
case can therefore stop the run. The command builds the generated Rust once,
then runs the selected cases in file and declaration order. Each case gets
fresh local storage, requests, mock responses and call counts. Your deployment
files and databases stay unchanged.

Use the exit status in your build script. Zero means at least one case ran
and all selected cases passed. Any failed case, empty suite, unmatched filter,
validation error or build failure gives a nonzero status. A passing offline run checks your
rules against the scripted replies. Verify the provider's actual contract
separately in a [test environment](http.md#use-a-real-service).

## Test AI inference

Use [the offline AI examples](ai.md) to match task inputs, attach a file to a
case and compare a generated report byte for byte. Select each script with
`use_mock`. A missing fixture or an exhausted sequence fails the case.
No model installation or service account is required.

## Act while an activity is running

Use a gateway to choose a path when execution reaches the gateway.
Use an attached event when the decision can change while an activity
is running or waiting. The examples in `examples/boundary-events/`
form a single project. From the checkout root, run the following commands.
All provider responses come from local scripts.

```sh
cargo run -p blkit-cli -- test examples/boundary-events
cargo run -p blkit-cli -- test examples/boundary-events --case concurrent_price
cargo run -p blkit-cli -- test examples/boundary-events --case reminder_keeps_request
cargo run -p blkit-cli -- test examples/boundary-events --case rejected_postcode
```

### Change a decision before the join

In `concurrent.bl`, approval
and pricing start in parallel. The condition attached to approval reads
`price.result > 0`. The process enables it with
`flow approval.priced -> fallback;`. The condition waits for the sibling
to publish a value. A published null is available for nullable expressions.
A branch that an OR split skipped supplies no value. Each split visit
starts fresh. The predicate can see sibling values before the join, while
ordinary bindings still need a value on their own path.

With an amount of 9, pricing interrupts the open request. The fallback adds
one and supplies the original left join input. The test checks both 10 and
9 in the result without submitting an answer. With an amount of zero,
`keep_request` submits an answer and checks that the ordinary path uses it.
An interrupting condition that is already true on entry skips dispatch.
A continuing condition can fire again after it observes false and then true.

### Send a reminder and keep the request open

In `approval.bl`, a one-second
timer creates a second request. The test answers the reminder first and
then answers the original approval. Each request keeps its own ID. The
reminder ends at `boundary_end notified {}`. If approval finishes first,
publication of the result waits for the reminder branch.

A scheduled wake and pending input can coexist in `waiting`. A response
can wake the worker early. After a continuing timer fires once, the host
can return to `waiting-for-input`. A restart preserves the due instant.
A committed reply protects that request from a later interrupt. If the
interrupt wins first, the request disappears and a late submission fails.
Refresh the instance after an SSE change notification.

### Handle a final failure

In `carrier.bl`, a simulated
422 selects the first matching error filter. Its fallback follows the
filtered route. Both the rejection case and the delayed-call case check
that the carrier was contacted once. A timer can interrupt a call, but
the carrier might already have processed it. Preserve provider idempotency
and reconcile uncertain submissions before taking further action.

The `retry_before_filter` case receives 503 and then 422. The first
POST might have succeeded, so the process still takes the uncertain
route and requests reconciliation. The test checks both calls.

Error filters run after the existing retry policy. Use the modeled
`outcome` and `reason`, plus nullable `status` for HTTP and AI.
A child error exposes its terminal name as the reason. Cancellation,
ownership loss and the enclosing deadline stay outside error handling.
Keep existing `on` handlers or switch the error family for that host to
qualified flows. Child `on cancel` and `on terminate` remain independent.

In `triage.bl`, an entry condition sends a nonempty message straight to
classification. A refusal selects the first error route. An uncertain
response reaches the fallback. The delayed case interrupts inference
after one submission. In `child.bl`, a named child error selects the
filtered handler, while a child cancellation uses `on cancel`.

Deploy supporting workers before starting a new process version with
boundaries. Existing graphs keep their checkpoint format. To roll back,
direct new starts to the previous version and keep matching workers for
in-progress instances until they drain. Preserve their checkpoints and
pending requests.
