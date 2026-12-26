# Design

## Context

See [the proposal](proposal.md) for the user need. Today's `input_request` waits for an inbound reply. The generated node must initiate its own call, so it needs a different lifecycle. Core already supports asynchronous work, bounded permits and fenced checkpoints. Its generic async callback receives values and fields, without authority to reserve a durable attempt. A callback that sends immediately would leave a crash between an external effect and the first local record of the send.

The language currently limits authored task kinds and reserves `on error` for subprocesses. The build contract excludes HTTP dependencies from workers. The deltas explicitly allow the new kind, give it distinct outcomes and separate client support from the inbound server.

## Goals / Non-Goals

**Goals**

- Keep the process author in typed BLKit from input binding through response handling.
- Let an operator see which destinations a worker may contact and which actions need reconciliation after an interruption.
- Use the same execution path for local, combined remote and separate workers.

**Non-goals**

- General scripting, dynamic hosts or paths, arbitrary headers, OAuth flows, multipart transport, streaming APIs, webhook listeners and provider-specific adapters.
- Exactly-once effects, undoing a delivered request, or deduplicating two independently admitted business instances.
- Direct multi-instance or task-loop modifiers on HTTP peers. Existing bounded graph cycles and child calls can revisit an HTTP peer.

## Decisions

### 1. Declare a peer with a closed interface

The following proposed source obtains a quote. The carrier in this example agrees to deduplicate POST requests using the supplied key.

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

An input of `{"postcode":"0800","weight":"4.2"}` sends `{"destination":"0800","weight":"4.2"}`. A JSON answer of `{"amount":"16.00","currency":"AUD"}` becomes a ShippingQuote. The response body is the value of the single output. An error handler may instead bind `shipping_quote.reason` and `shipping_quote.status` to a decision or an end event. A task with no registered handler records the failure and invokes ordinary execution failure handling. A modeled error event retains its existing business-error semantics.

For a lookup use `method GET;` with an optional `query { destination: postcode }`. GET accepts Bool, String and Number values. Encode UTF-8 components individually and use lowercase Boolean and decimal text. Body and query blocks take comma-separated key and input-name pairs, with identifier or quoted wire keys. Closing braces end these blocks. Scalar properties end in semicolons. Resolve named dictionaries recursively and reject unsupported nested types, duplicate keys and unsafe URL forms at the source span. Use a preceding decision for transformations. This avoids adding a second expression language inside the transport.

Extend peer parsing in `compiler.rs` and `graph.rs`, scope resolution, semantic validation, and the existing route analysis. A successful call produces only its declared port. A failure produces only the diagnostic ports. An explicit null status is present. Check conditions, joins, forwarded bindings and cyclic reentry with those facts. Reusing subprocess labels would make existing invalid flows ambiguous.

### 2. Preserve the typed boundary

In `codegen/graph.rs`, emit a typed request builder, exact decoder and per-node completion type. Keep graph registrations immutable. Bind the work to the instance, child path, activation, node and attempt. Generate a disjoint success or diagnostic value so two producers returning ShippingQuote cannot complete each other's work. Decode only at the HTTP boundary using existing BLKit field and decimal rules. Check duplicate keys before a general JSON map can discard them. A live result flows directly into generated Rust fields. A generic dictionary or raw JSON output would lose the compile-time handoff.

Keep graph descriptions and typed codecs transport-independent. Add an optional `outbound-http` worker capability in core. Select it from actual graph usage, including subprocesses, when generating manifests in `project.rs`. A reusable Rust crate or single-file output supplies descriptions to a host that enables the worker capability and provides a durable execution context. Synchronous execution and hosts without that context must reject the call before any I/O. Do not let a public single-step entry point bypass the reservation.

### 3. Let the worker own transport and credentials

Use one reusable asynchronous client per worker with explicit time and size limits. Evaluate the already locked reqwest version with a minimal TLS feature set. Disable transparent retries, redirects, ambient proxies, cookie storage and automatic decompression. Request identity encoding and reject unsupported encodings. Bound request serialization and streamed response reads, covering missing or misleading lengths. Parse `application/json` and `application/*+json` with optional parameters. Verify certificates and hostnames, including against a test CA for loopback fixtures. Follow [RFC 9110 on certificate verification](https://www.rfc-editor.org/rfc/rfc9110.html#section-4.3.4) and [method idempotency](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.2.2).

Separate service identity from its location. Resolve a service by namespace and version when compiling the request. Reuse `service carrier;` on other nodes with distinct paths. Service identifiers map to uppercase configuration keys shared by that worker. Reject conflicting authentication requirements for a shared key. An anonymous service uses `http_service carrier {}`. The node cannot override the service authority or authorization header.

Use the remote executable convention of an optional explicit `--env-file PATH` with process settings taking precedence. Support the same selection for a local worker without linking PostgreSQL. Read deployment settings once at startup. Never select an environment by naming convention. An example staging file for the shipping worker follows.

```text
BLKIT_HTTP_ALLOWED_ORIGINS=https://sandbox.carrier.example
BLKIT_HTTP_CARRIER_BASE_URL=https://sandbox.carrier.example
BLKIT_HTTP_CARRIER_ORIGIN=https://sandbox.carrier.example
BLKIT_HTTP_CARRIER_TOKEN_FILE=/run/secrets/carrier-token
```

With that file the quote goes to `https://sandbox.carrier.example/quotes`. To promote the same binary, supply the production origin in all three origin settings and mount that deployment's token. For development choose the development origin or run entirely with mocks. Keep service credentials and databases separate between environments.

Parse the base as a bare HTTPS origin and compare scheme, host and effective port against the comma-separated allowlist. The independent credential origin pins the token to its intended service even if only the base URL is overridden. Append the validated path and then encode query data. Reject absolute URLs, path traversal and ambiguous encodings. Read nonempty single-line token files only for bearer services used by the worker. Restart workers to rotate credentials. Reject invalid configuration before registration. Restrict outbound network access in deployment as an additional control.

Log instance, node, attempt, elapsed time, reason and status only. Map client errors to closed codes `configuration`, `request_limit`, `connection`, `tls`, `timeout`, `http_status`, `response_limit` and `invalid_response`. Keep raw error chains, authorization, query values and response bytes out of logs and public failures. Typed outputs intentionally bound into process data are ordinary persisted business data.

### 4. Reserve each attempt before dispatch

Use the existing executor in `runtime/scheduler.rs`, the nested child traversal and the checkpoint commit path for each store. Add an HTTP-specific activation role and a persisted state for each outstanding call. Generate an opaque random operation ID once per activation. Use that ID as the provider key only for a POST declaring `idempotency provider;`. Never use a payload hash as the identity of a business action.

| Phase | Durable action | What can happen next |
|---|---|---|
| Ready | Resolve typed inputs and validate limits. Acquire capacity and check ownership, cancellation and deadlines. | Save the first reservation. |
| Reserved | Store operation ID, owner path, activation, request fingerprint, attempt count, first reservation time and remaining policy information. | Only the live executor that confirmed the reservation may send this attempt. |
| Waiting | Save the observed failure, any unresolved uncertainty and next eligible time. | Release capacity and use durable wake scheduling. Recheck budget before reserving another send. |
| Resolved | Commit typed success or a sanitized outcome and route together. Keep an unhandled failure recorded before failing the attempt. | Dispatch successors only after commit. Never resend on recovery of a resolved call. |

The request fingerprint covers the transport mode, service name, method, resolved canonical destination, authentication policy and exact deterministic query or body bytes, excluding secret values. Regenerate bytes from immutable captured typed inputs and verify the fingerprint on recovery. Preserve the stable identity across retries and lease generations. On local restart or handoff, compare the effective destination with the reserved request before dispatch. A mismatch fails closed with the original intent preserved. Token rotation on the same origin leaves the identity unchanged. Validate identity, method, policy, path, counts, phase, timestamps and role against the compiled graph before advancing. Distinguish a fresh activation from an unresolved reservation in the checkpoint format. Reject incompatible snapshots. Do not rely on missing fields to authorize a second send.

Serialize reservations and completions in the scheduler alongside sibling commits. Never hold a database transaction, pooled connection or checkpoint lock over network I/O. On ambiguous storage commit stop dispatch and reload durable progress. Claim fencing protects stored state. A worker can lose its lease while an external server is processing a call. A local transaction alone cannot prevent the remote effect.

### 5. Keep call retries separate from process retries

Use the process retry syntax inside the peer for an independent finite budget. Absence means no extra sends. Count the first reservation even when a crash precedes the actual send. Use checked exponential delays from the observed failure or discovery of an interrupted attempt. Measure the retry window from the first reservation. On a retry, respect the remaining window and enclosing deadlines. Backoff does not occupy a permit. Disable transport retries so the durable count covers every send.

| Observation | Result when no further send is allowed |
|---|---|
| Valid 2xx JSON | Commit the typed success. |
| Invalid GET response or transport failure | Take `http_failure`. |
| Failure known to precede POST transmission, redirect or definite rejection such as 422 or 429 | Take `http_failure` unless a prior attempt remains unresolved. |
| Possible POST transmission with no reliable result, 408, 5xx or unusable 2xx | Take `uncertain`. Preserve uncertainty across later inconclusive attempts. |
| Cancellation or enclosing deadline | Follow existing process or child control rules. Discard late replies. |

Only outcomes listed in the outbound and runtime specs qualify for retry. TLS, request limits and invalid JSON never trigger automatic retries. A POST retry requires an explicit assertion that the provider deduplicates the same key and request for the entire replay window. Treat a restored reservation as potentially sent. A GET can retry within budget. A POST without that assurance takes the uncertain path on resume, even if no packet left the worker. Show users how to correlate a business reference and check the provider before deciding whether to create another operation.

Worker loss still consumes the existing process recovery budget. The example has no process retry clause, so a lost worker can leave the instance failed for operator reconciliation. A node retry policy alone never revives a terminal process. When process retry is permitted, restoring the same call cannot replenish its node budget. A committed unhandled outcome is surfaced again without another send. This avoids multiplying attempts across process, child and HTTP retry layers.

### 6. Replace the transport for local development

`blkit run --mock [PROJECT_DIR]` defaults to the current project. Build a separate local runner from the same compiled processes. Use a temporary local database, private attachment directory and loopback listener, report the address and dispose of these resources on exit. Keep Cargo caches reusable, avoid modifying the deployment manifest or lockfile, and never load live configuration. Reject projects with no executable sources. Provide help, completion and diagnostics like the other CLI commands.

Classify file suffixes before normal discovery in `project.rs`. Keep the existing hidden and target-directory exclusions. Reserve `*.mock.bl` and `*.test.bl` at any depth. Only the mock loader parses the former. Only the separate testing proposal parses the latter. Do not treat an arbitrary directory named `tests` as hidden. Reject attempts to transpile development files directly. Keep mock dispatch, fixture parsers and the invocation recorder out of production generated applications.

For example, save the following in `tests/mocks/carrier.mock.bl`.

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
```

Resolve the target in the fixture scope. A matcher compares declared input values before wire encoding. Here the Number literal is numeric in the matcher and a decimal string in the carrier JSON. Match all listed fields, with a nonempty subset unless the node has zero inputs. A fixture can instead contain `timeout;`, `connection_failure;`, or `respond { status: 200, raw: "not JSON" }`. A `delay "250ms";` before an event delays just that event. Require at least one event. Reject a dangling delay and conflicting raw and structured bodies. Accept intentionally malformed response bytes so tests exercise the live decoder.

Inject the mock transport at construction. It has no live client or credential resolver. Keep request construction, limits, outcome classification, retries and checkpoints in the shared path. Every actual send consumes the next scripted event once. Use a run-local ledger keyed by process instance, fixture and stable attempt identity for cursor updates and counts. Keep distinct instances isolated. For overlapping concurrent calls sharing a sequence, fail an ambiguous ordering and require narrower matchers. Never choose the first matching fixture by file order. No match, overlapping matches or exhausted events are fixture errors that bypass business handlers. Report file and peer without request data.

The `add-process-testing` proposal uses this same engine for automated assertions. Allow each case to select its fixture files explicitly. The interactive command uses all discovered mocks. No command combines mocked and live business requests within a run.

## Risks / Trade-offs

- A provider can ignore a key or expire it too soon. Document the provider contract, keep automatic POST retries opt-in and demonstrate reconciliation.
- Saving intent costs a write per attempt. A crash before sending can trigger unnecessary manual review. Test both sides of the send boundary and retain this conservative behavior.
- A test that races an arbitrary sleep against a provider can pass without exercising recovery. Use a controlled server, request counters and explicit barriers before transmission, after acceptance and before result commit.

## Migration Plan

No historical checkpoint conversion is planned. Build matching compiler and runtime versions, configure executing roles and deploy the new process version before directing submissions to it. For rollback, stop new submissions to that version and retain matching workers for outstanding calls. Reconcile ambiguous operations before reissuing business actions. Existing projects without HTTP calls require no additional settings.
