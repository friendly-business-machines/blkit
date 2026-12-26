# Get a shipping quote from a carrier

Suppose the carrier owns the current rates. Send a postcode and a parcel weight,
then use the returned amount and currency as a typed quote. This guide starts with
an offline provider so you can exercise retries without a network account.

## Create a project

Follow [First project](start.md) to install BLKit, Rust, curl and jq.
Create an empty directory and save the following three files in it.
The project targets separate production services. The mock command runs
locally without PostgreSQL or cloud storage.

### blkit.toml

```toml
[project]
name = "parcel"
blkit = "0.1.0"
build_target = "api-worker-split"
```

### shipping.bl

```bl
namespace shipping;
version "1";

ShippingQuote = {amount: Number, currency: String};
http_service carrier { auth bearer; }
start_event parcel { output postcode: String; output weight: Number; }

http_request shipping_quote {
  input postcode: String;
  input weight: Number;
  method POST;
  service carrier;
  path "/quotes";
  body { destination: postcode, weight: weight }
  timeout "5s";
  idempotency provider;
  retry max_retries 2 retry_for "30s" retry_delay "1s" backoff exponential;
  output quote: ShippingQuote;
}

end_event quoted { input quote: ShippingQuote; }
error_event carrier_unavailable {}
error_event check_with_carrier {}

process quote_parcel {
  flow parcel -> shipping_quote;
  bind parcel.postcode -> shipping_quote.postcode;
  bind parcel.weight -> shipping_quote.weight;
  flow shipping_quote -> quoted;
  bind shipping_quote.quote -> quoted.quote;
  flow shipping_quote -> carrier_unavailable on http_failure;
  flow shipping_quote -> check_with_carrier on uncertain;
}
```

The compiler resolves `carrier` within namespace `shipping`, version `1`.
The two bindings supply the typed inputs. The body mapping renames `postcode`
to `destination`. The carrier receives one JSON object.

```json
{"destination":"0800","weight":"4.2"}
```

Keep postcodes as strings, including any leading zeros. BLKit also represents
decimal Numbers as strings on the wire. A successful response must contain
the quote itself, without a `quote` wrapper.

```json
{"amount":"16.00","currency":"AUD"}
```

Only a 2xx response with a JSON content type and the declared shape reaches
`quoted`. Missing, extra or duplicate fields invalidate the response.
A Number supplied as a JSON number instead of a decimal string also fails.

### tests/mocks/carrier.mock.bl

Create the nested directories first. Match the inputs to the BLKit node,
before the wire mapping. In the matcher `weight` is a Number literal.

```bl
namespace shipping;
version "1";

mock shipping_quote {
  when { postcode: "0800", weight: 4.2 }
  respond { status: 503, body: {} }
  respond { status: 503, body: {} }
  respond { status: 200, body: { amount: "16.00", currency: "AUD" } }
}

mock shipping_quote {
  when { postcode: "9999" }
  respond { status: 422, body: { error: "Unsupported destination" } }
}

mock shipping_quote {
  when { postcode: "3000" }
  respond { status: 201, raw: "incomplete JSON" }
}
```

## Run the offline service

From the project directory, run the following command. The first build needs
Cargo and access to the project's dependencies.

```sh
blkit run --mock
```

Copy the loopback URL printed after `Mock mode listening on`.
In another terminal, paste it at the prompt and run the request.

```sh
read -r base
id=$(curl -fsS -H 'Content-Type: application/json' \
  -d '{"postcode":"0800","weight":"4.2"}' \
  "$base/processes/shipping/1/quote_parcel/instances" | jq -r .id)
curl -fsS "$base/instances/$id" | jq '{status,result,terminal_name,error}'
```

Repeat the last GET until the instance finishes. The first two attempts return
503. After delays of one and two seconds the third attempt returns 200.
Expect `completed` and the quote shown above. Submit a new instance to
start the sequence again. Try the following changes one at a time.

| Postcode | Expected result | Why |
| --- | --- | --- |
| `9999` | Business error at `carrier_unavailable` | The carrier explicitly rejects the request with 422. There is no retry. |
| `3000` | Business error at `check_with_carrier` | A POST returned 201 with an unusable answer. The external action might have succeeded. |
| `0800` with weight `"5"` | Failed instance with a fixture diagnostic | No script matches both values. Check the fixture before changing business rules. |

Stop the service with Ctrl+C. The runner discards its private database and
attachments. The generated deployment under `.blkit/` stays unchanged.

## Write other scripts

Use one or more `mock` declarations per `*.mock.bl` file. Each `when`
matches a nonempty subset of inputs by typed equality. Use `when {}` only
when there are no inputs. Each matching send consumes the next event.
A new process instance has its own cursor. An exhausted sequence, overlapping
matches or concurrent calls competing for one sequence fail the run.
Use distinguishing inputs for parallel branches.

Use `timeout;` or `connection_failure;` in place of a response. To delay
one event, place `delay "250ms";` immediately before it. Use either `body`
for structured JSON or `raw` for text, including deliberately broken JSON.
The same decoder and timeout apply to mock and live responses.

The interactive command loads every discovered mock. It has no live client.
Ordinary transpilation excludes both `*.mock.bl` and `*.test.bl` at every
depth. Other `.bl` files under `tests/` still belong to your application.

## Use a real service

Confirm the carrier accepts the path and payload above. The example assumes
a provider that deduplicates identical requests with the same `Idempotency-Key`
for the entire retry window. If the carrier gives no such guarantee, remove
both the `idempotency` and `retry` declarations. An uncertain result then
needs manual reconciliation.

Follow [Build and operate](operate.md) to prepare the database and storage.
[Configure the carrier](operate.md#configure-outbound-services) on the worker.
Build both packages in the project directory.

```sh
blkit transpile
cargo build --release --manifest-path .blkit/Cargo.toml
cargo build --release --manifest-path .blkit/api/Cargo.toml
```

Start the installed worker with the selected settings file and start the
API separately. Send the same request to the API URL. Each live submission
can create a new external action. Use a provider-approved test environment
before going live.

```sh
parcel-worker --env-file /run/config/parcel.env 32 5000
# In the API deployment
parcel-api 127.0.0.1:3000
```

## Route an unsuccessful call

A handler can bind `shipping_quote.reason` to a String input and
`shipping_quote.status` to a nullable Number input. Status is null when
no response status was observed. Only the ordinary flow can read the quote.
An omitted handler leaves a recorded execution failure.

| Observation | Reason | GET route | POST route | Eligible for retry |
| --- | --- | --- | --- | --- |
| Invalid worker configuration | `configuration` | Startup stops or failure | Startup stops or failure | No |
| Request over limit | `request_limit` | Failure | Failure | No |
| Could not connect | `connection` | Failure | Failure | Yes |
| Certificate verification failed | `tls` | Failure | Failure | No |
| Connection interrupted after possible send | `connection` | Failure | Uncertain | Yes |
| Attempt timed out | `timeout` | Failure | Uncertain | Yes |
| Redirect or definite rejection | `http_status` | Failure | Failure | Only 429 |
| 408 or 5xx | `http_status` | Failure | Uncertain | Only 408, 500, 502, 503 and 504 |
| Oversized 2xx response | `response_limit` | Failure | Uncertain | No |
| Unusable 2xx response | `invalid_response` | Failure | Uncertain | No |

Failure means `on http_failure`. Uncertain means `on uncertain`.
A prior unresolved POST stays uncertain until a valid success resolves it.
For example, a lost reply followed by 422 still requires reconciliation.
A process cancellation or deadline takes precedence over either route.

A retry policy limits extra reservations and elapsed time from the first
reservation. Backoff doubles after each failure and releases the task slot.
A process retry cannot reset this budget. A new visit to the node creates a new
operation. See [recovery and reconciliation](operate.md#reconcile-an-interrupted-call).
