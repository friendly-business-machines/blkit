# Design

## Context

BLKit's `http_request` maps fields directly and decodes one complete response into its declared type. A model response wraps the answer, usage and finish state. The compiler already checks outcome availability in `semantic/graph.rs` and the runtime binds typed HTTP completions in `compiled_graph/http.rs`. Reuse those patterns. The existing `uncertain` label is HTTP-only.

Uploads are ordered by the server starting at zero. `AttachmentReader` resolves a start or a specific reply by instance and request ID. It is currently a trusted Rust interface. Remote workers may read uploaded objects and cannot insert `instance_attachments` rows.

## Goals / Non-Goals

Provide one API-oriented inference operation with a predictable typed boundary. The first delivery is usable entirely through fixtures. It includes no provider installations, coding agents, model runners, interactive sessions, browser tools, retrieval or general filesystem access. There is no claim of factual accuracy or provider-side deletion.

## Decisions

### Separate the author contract from transport

An `ai_task` can operate on typed values alone. For example, a classifier can take a single `String` and return a typed result for a decision. A task that needs a file declares an `Attachment` input and binds it explicitly, as in this example.

```bl
namespace documents;
version "1";

Analysis = {review: Bool, explanation: String};
ai_service analysis_service {}
start_event received { output criteria: String; }

ai_task analyse_document {
  service analysis_service;
  input criteria: String;
  input document: Attachment;
  prompt "Check the document against the supplied criteria and explain whether it meets them.";
  timeout "45s";
  output analysis: Analysis;
  output report: Attachment from analysis.explanation as markdown;
}

end_event analysed { input result: Analysis; }
error_event manual_review {}

process check_document {
  flow received -> analyse_document;
  bind received.criteria -> analyse_document.criteria;
  bind received.attachments[0] -> analyse_document.document;
  flow analyse_document -> analysed;
  bind analyse_document.analysis -> analysed.result;
  flow analyse_document -> manual_review on ai_failure;
  flow analyse_document -> manual_review on ai_refusal;
  flow analyse_document -> manual_review on ai_uncertain;
}
```

Use ordinary string literal escaping. Treat `attachments[INDEX]` as a special binding source only on starts and replies. Resolve it independently of any business port named `attachments`. Only use the current activation's accepted reply. Other generated file outputs bind by ordinary qualified name. File handles have no literal form, conversions, general expression operations or public result representation. Support `as text` and `as markdown` on non-null String fields and `from analysis as json` on the complete business value. Reject unsafe or ambiguous declarations in the compiler.

Extending generic HTTP mappings would make authors describe provider envelopes and handle untrusted inner JSON. Generate a dedicated producer-specific result type and checked bindings instead. Share the existing identifier, availability, exact decimal and duplicate-key checks. The schema root is a closed object with a required `result` field, even for scalar outputs. All dictionary keys are required. Nullable fields explicitly allow null. Use strings for decimals and a checked decoder even for constrained output. A provider never supplies a storage key or filename.

### Keep the provider boundary narrow

Create a worker-only interface under `blkit-core`. Prepare an immutable call from the schema, prompt, explicit bindings, validated file content and effective service settings. Adapters receive no graph, attachment reader or full process state. Return a bounded response and normalized finish reason, status and optional counts. Decode the business value in generated code. Use a schema-aware mock transport in this delivery and an explicit unavailable live binding until providers land. Preserve the compiled service inventory in generated workers including subgraphs. Feature-gate all clients out of reusable crates and API roles.

Set initial ceilings of 8 files, 8 MiB aggregate attachment content, 16 MiB encoded request, 2 MiB encoded response, 2 MiB aggregate derived files and 4096 requested output tokens. Enforce smaller deployment and adapter limits first. Check sizes while reading and after encoding. Support validated UTF-8 text, Markdown and JSON as data plus provider-supported PDF, PNG and JPEG inline parts. Match declared media and basic format signatures. Never fetch document links or forward original filenames or storage metadata. Send only explicitly selected content. No raw prompt, body, output, token, file contents or storage identifiers in telemetry. Log stable reason and optional token counts with the existing event context. The declared business result remains visible wherever the application routes it.

### Preserve ownership through storage and recovery

Adapt the existing outbound reservation, typed completion, checkpoint and claim machinery. Persist a versioned identity for the logical binding, bounded request digest, schema, selected document identities, effective destination, backend and model, excluding credentials. Always verify the saved activation and immutable business inputs before advancement. A committed result is authoritative. An intact unfinished reservation resolves to `ai_uncertain` without recreating a changed request. A corrupt reservation fails before dispatch. Process retries never erase reservations. Each authorized new graph visit has its own budget.

Do not implicitly retry inference. Classify local validation, authentication, throttling and definitive rejection as failure. Explicit refusal takes precedence over generic envelope errors. Use uncertainty for interrupted, timed-out or ambiguous server outcomes after possible submission. Return stable codes such as `invalid_input`, `unsupported_media`, `invalid_response`, `truncated`, `rate_limited`, `refused`, `timeout` and `interrupted`. Process cancellation and deadlines win over late completions. A missing, malformed or mismatched response never becomes a typed success.

Render generated files inside the trusted worker. Store under a distinct private prefix with fresh object IDs per attempt and a path derived from instance, activation and output identity. Persist opaque typed references and content integrity evidence in the fenced checkpoint. No uploaded object mutation, ingress table insert or new public download route. Require a read/write/delete probe confined to the generated prefix only on producing workers. A read-only worker serving other projects remains valid. Clean up newly written objects on definite loss, leave ambiguous writes private until commitment can be reconciled, and document orphan inspection and backup with the instance. Never delete an object on an ambiguous commit. A new object ID avoids clobbering another generation. Rendering text keeps file creation consistent without entrusting privileged file operations to a model.

### Test the same typed path offline

Extend `mocks.rs`, `testing.rs` and the CLI case runner. Reuse `use_mock` and `expect calls`. For example, `attach received "fixtures/document.txt" as "text/plain";` after case input adds the next file. Group reply attachments with the immediately preceding scripted reply. A fixture can use `mock analyse_document { when { criteria: "Require a date", document: file("document.txt") } respond { result: { review: false, explanation: "A date is present" } } }`. Resolve relative files against the declaring fixture, require project containment and compare selected bytes. Use explicit alternative responses for raw invalid output, failure, refusal and uncertainty. Preserve mock sequence position with the activation. Fixture errors always fail the case. Prove zero network activity with failing sentinels even when live settings exist.

### Examples for the user guide and integration tests

A support request classifier can route a message by topic using only its text. An invoice review can compare a selected PDF with a bound amount and generate a report. In both examples, the process decides how to act on the validated result and how to handle a refusal. Neither workflow requires a particular provider.

## Risks / Trade-offs

- A crash before transmission can yield uncertainty. This is conservative and prevents accidental duplicate billing.
- Prompt injection can distort an analysis. Keep data separate, expose no tools and show deterministic or human review before consequential actions.
- A lost commit may strand an object. Isolate the prefix, retain uncertain objects and reconcile against durable references before deletion.
- Provider-specific limits can exclude models. Reject incompatible configurations or inputs explicitly. Never silently drop an attachment or relax a schema.

## Migration Plan

Ship the offline contract first. Keep existing graphs and HTTP semantics unchanged. Roll out matching workers and storage policies before accepting the new process version. Drain that version before reverting workers and retain private objects for outstanding executions. Apply the provider proposals on the rebased published foundation.
