# Classify messages and review files with AI

An `ai_task` describes a single inference. Give it a prompt, the inputs it can
see and the type you expect back. Your deployment chooses the service settings.
The examples below run together without a provider account, an API key or a
local model. You need the [CLI and Rust](start.md).

## Classify a support message

Create an empty directory. Save these files at its root. The first process
sends a single message and receives a topic. It gives the service no access
to the ticket database, other fields on the customer record or local files.

### blkit.toml

```toml
[project]
name = "intake"
blkit = "0.1.0"
build_target = "api-worker-split"
```

### support.bl

```bl
namespace support;
version "1";

ai_service triage {}
start_event opened { output message: String; }

ai_task classify {
  service triage;
  input message: String;
  prompt "Classify the message by topic. Return a short label.";
  output topic: String;
}

xor_split approved_topic {}
end_event labelled { input label: String; }
error_event manual_review {}

process route_message {
  flow opened -> classify;
  bind opened.message -> classify.message;
  flow classify -> approved_topic;
  flow approved_topic -> labelled when classify.topic == "billing";
  flow approved_topic -> manual_review else;
  bind classify.topic -> labelled.label;
  flow classify -> manual_review on ai_failure;
  flow classify -> manual_review on ai_refusal;
  flow classify -> manual_review on ai_uncertain;
}
```

A result of type `String` guarantees a string, but the label could still be
wrong. This team accepts only the label `billing` for automatic routing.
The gateway sends every other label to manual review. A refusal, malformed
response or uncertain outcome also ends with that named business error. Your application can put those cases into a review queue.

### support.mock.bl

```bl
namespace support;
version "1";

mock classify {
  when {message: "Please resend my receipt"}
  respond {result: "billing"}
}
mock classify {
  when {message: "Please update my details"}
  respond {result: "change_details"}
}
mock classify {
  when {message: "Please call me"}
  refusal;
}
mock classify {
  when {message: "Unknown topic"}
  respond {raw: "not JSON"}
}
```

The fixture uses `result` for the checked answer. The `raw` form deliberately
sends bad data through the same decoder. Each `when` describes the values
bound to that task. A matcher can omit inputs if it still selects one script.

### support.test.bl

```bl
namespace support;
version "1";

test billing {
  process route_message;
  use_mock "support.mock.bl";
  input {message: "Please resend my receipt"}
  expect completed "billing";
  expect calls classify 1;
}

test unrecognised_label {
  process route_message;
  use_mock "support.mock.bl";
  input {message: "Please update my details"}
  expect business_error manual_review;
  expect calls classify 1;
}

test refused_message {
  process route_message;
  use_mock "support.mock.bl";
  input {message: "Please call me"}
  expect business_error manual_review;
  expect calls classify 1;
}

test malformed_answer {
  process route_message;
  use_mock "support.mock.bl";
  input {message: "Unknown topic"}
  expect business_error manual_review;
  expect calls classify 1;
}
```

Run the four cases or start an interactive server from this directory.

```sh
blkit test
blkit run --mock
```

Copy the loopback address the server prints into `BASE` in another terminal.

```sh
curl -sS -H 'Content-Type: application/json' \
  -d '{"message":"Please resend my receipt"}' \
  "$BASE/processes/support/1/route_message/instances"
```

Use the returned ID in `curl -sS "$BASE/instances/$ID"`. The completed
result is `"billing"`. Stop the mock server with Ctrl+C.

## Review a document and reuse the report

Add the next three files in the same directory. The first task gets one
upload and a criterion. BLKit renders the checked explanation as Markdown.
The second task sees only that report. Neither task can fetch the other
uploads or choose a storage path. Treat user documents as untrusted data.
Have a person verify the original record before acting on the summary.

### review.bl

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

ai_task summarise {
  service analysis_service;
  input report: Attachment;
  prompt "Turn the report into a single sentence for a reviewer.";
  output summary: String;
}

end_event analysed { input result: String; }
error_event manual_review {}

process check_document {
  flow received -> analyse_document;
  bind received.criteria -> analyse_document.criteria;
  bind received.attachments[0] -> analyse_document.document;
  flow analyse_document -> summarise;
  bind analyse_document.report -> summarise.report;
  flow summarise -> analysed;
  bind summarise.summary -> analysed.result;
  flow summarise -> manual_review on ai_failure;
  flow summarise -> manual_review on ai_refusal;
  flow summarise -> manual_review on ai_uncertain;
  flow analyse_document -> manual_review on ai_failure;
  flow analyse_document -> manual_review on ai_refusal;
  flow analyse_document -> manual_review on ai_uncertain;
}
```

### review.mock.bl

```bl
namespace documents;
version "1";

mock analyse_document {
  when {criteria: "Require a date", document: file("form.txt")}
  respond {result: {review: false, explanation: "Date found."}}
}
mock summarise {
  when {report: file("expected.md")}
  respond {result: "The form includes a date."}
}
```

Create the two comparison files beside the fixtures. Use `printf` so the
expected report matches the exact bytes, including the absence of a newline.

```sh
printf '%s' 'Signed 2 May 2026' > form.txt
printf '%s' 'Date found.' > expected.md
```

### review.test.bl

```bl
namespace documents;
version "1";

test dated_form {
  process check_document;
  use_mock "review.mock.bl";
  input {criteria: "Require a date"}
  attach received "form.txt" as "text/plain";
  expect completed "The form includes a date.";
  expect calls analyse_document 1;
  expect calls summarise 1;
}

test no_document {
  process check_document;
  input {criteria: "Require a date"}
  expect business_error manual_review;
  expect calls analyse_document 0;
  expect calls summarise 0;
}
```

Run `blkit test` again. All six cases should pass. The missing upload takes
the review route before either call is made. Change the contents of
`expected.md` and rerun `blkit test --case dated_form` to see a failed
fixture match. Restore the file before continuing.

## Test the exceptional paths

- Put an `attach` immediately after the start input or its scripted reply.
  Multiple files follow declaration order. Select the first with
  `received.attachments[0]`. For a reply named `details`, write
  `attach details "form.txt" as "text/plain";` after `reply details {…}`
  and bind `details.attachments[0]`. Paths are relative to the declaring
  file and must resolve inside the project.
- Script repeated calls by writing multiple responses in a single mock.
  Each case starts a fresh sequence. A missing, ambiguous or exhausted
  script fails the test even if the process handles provider failures.
- Use `failure;` for a definite rejection, `refusal;` for a model refusal
  and `timeout;` or `uncertain;` for an unknown outcome. Avoid automatically
  resending uncertain work. A previous submission may have been billed.
- Add `expect calls classify 0;` to a case that bypasses the task. A case
  can combine HTTP and inference fixtures. Keep real customer data out
  of your examples.

For deployment, [choose a provider](providers.md) and configure each service
on the worker. The settings are independent of your process definition.

See [process testing](testing.md) for case selection and
[operations](operate.md#deploy-a-process-that-produces-private-reports)
for report storage and backups.
