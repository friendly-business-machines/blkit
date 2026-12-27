# Choose an inference provider

Start with [Classify messages and review files](ai.md). Run its six
cases with `blkit test`. This works without a model, account or internet
connection once your project builds offline. Use `blkit run --mock` with
the same scripts for interactive testing. Both modes ignore the live
provider settings below.

For resource-bound and regional deployments, see
[Deploy inference on Azure or AWS](enterprise.md).

## Deploy the same task twice

The support process binds `classify` to the logical service `triage`.
Build it once. A worker can deploy that binary with either of the following
settings. These examples assume you built just the support process.
If you include the document process too, configure its service separately.

Save one configuration as a private file outside the project. Pass its path
with `--env-file` to the generated worker or combined server alongside your
other deployment settings. Process environment values replace file values,
including empty ones. BLKit reads no implicit dotenv file. Restart the worker
to change a binding. API-only processes need no inference settings.

### Public OpenAI using Responses

Replace `synthetic-1` with an approved structured-output model and mount its
API key in a file readable only by this worker.

```dotenv
BLKIT_AI_ALLOWED_ORIGINS=https://api.openai.com
BLKIT_AI_TRIAGE_BACKEND=openai
BLKIT_AI_TRIAGE_MODEL=synthetic-1
BLKIT_AI_TRIAGE_ORIGIN=https://api.openai.com
BLKIT_AI_TRIAGE_KEY_ORIGIN=https://api.openai.com
BLKIT_AI_TRIAGE_KEY_FILE=/run/secrets/triage-openai
```

### Private endpoint using Chat Completions

This example assumes an internal gateway that explicitly supports anonymous
requests. It has to accept the selected protocol, strict response schemas
and every enabled attachment type. Confirm support before sending any data.

```dotenv
BLKIT_AI_ALLOWED_ORIGINS=https://compatible.test
BLKIT_AI_TRIAGE_BACKEND=openai
BLKIT_AI_TRIAGE_MODEL=synthetic-1
BLKIT_AI_TRIAGE_ORIGIN=https://compatible.test
BLKIT_AI_TRIAGE_PROTOCOL=chat-completions
BLKIT_AI_TRIAGE_AUTH=none
```

Set `_PROTOCOL=responses` for the default path `/v1/responses` or
`chat-completions` for `/v1/chat/completions`. BLKit never tries another
path on failure. The custom origin must specify `_AUTH=none` or
`_AUTH=bearer`. For bearer, add a dedicated `_KEY_FILE` and set
`_KEY_ORIGIN` to that exact HTTPS origin. Remove both settings for
anonymous access. Only anonymous, explicitly approved literal loopback
addresses such as `http://127.0.0.1:8080` may use HTTP.

## Before starting workers

- Uppercase each logical service name in its settings. Give services in
  different namespaces and versions distinct names in one deployment.
  The worker checks child processes too. Missing services, ambiguous names,
  unfamiliar settings on active services, empty values and invalid key files
  stop startup. A successful start checks configuration locally. It cannot
  establish model availability or account permission.
- List exact bare HTTPS origins, separated by commas, in
  `BLKIT_AI_ALLOWED_ORIGINS`. Omit credentials, paths, query strings and
  fragments. Use the platform certificate store. The client ignores proxy
  settings and follows no redirects.
- Use a different single-line key file per authenticated service. Supply its
  exact `_KEY_ORIGIN` even for public providers. Use printable ASCII without
  spaces, up to 16 KiB. Do not put keys in source, dotenv values, command
  arguments or test fixtures. No ambient provider account is selected.
- Use an approved model ID of up to 256 ASCII characters beginning with
  a letter or digit. Subsequent characters can also include `.`, `_` and
  `-`. A model ID cannot change the request path.
- Assess retention, privacy, location and cost before enabling a provider.
  It receives the instruction, declared output schema, bound values and
  selected file content. Text in a file may itself contain private data or
  misleading instructions. Keep sensitive information out of schemas.
  Disabling optional response storage does not override provider policies.
  Authorize consequential decisions separately in your process.

## Select a supported protocol and model

Use these values for `_BACKEND` and `_ORIGIN`. For authenticated services,
mount the key as above. The worker selects the header and path. Only
`openai` accepts `_PROTOCOL`, `_AUTH` and custom origins.

| Backend and API | Origin | Authentication | Optional media | Decimal output |
| --- | --- | --- | --- | --- |
| `openai` [Responses v1](https://developers.openai.com/api/reference/resources/responses/methods/create) | `https://api.openai.com` or approved custom | Bearer or custom anonymous | Images, PDF | Yes |
| `openai` [Chat Completions v1](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) | Same as Responses | Same as Responses | Images | Yes |
| `anthropic` [Messages v1](https://platform.claude.com/docs/en/api/messages/create), version 2026-10-21 | `https://api.anthropic.com` | API key | Images, PDF | Yes |
| `gemini` [generateContent v1beta](https://ai.google.dev/api/generate-content) | `https://generativelanguage.googleapis.com` | Google API key | Images, PDF | No |
| `xai` [Grok Responses v1](https://docs.x.ai/developers/rest-api-reference/inference/responses) | `https://api.grok.com` | Bearer | Images | Yes |

### Data and limits

All five paths send bound values and UTF-8 text, Markdown or JSON files.
The worker labels each file by its input port. Enable binary inputs only
after confirming that the model accepts them **together with structured
output**. For example, set `BLKIT_AI_TRIAGE_MEDIA=images,pdf` for a model
that handles both inline JPEG or PNG images and PDF documents. Use
`images` or `pdf` to allow just one category. Omit the setting for text
only. An unsupported setting prevents startup. An unsupported file produces
`unsupported_media` before submission.

Output schemas support strings, booleans, lists, nullable values and closed
records. All record fields are required, including nullable fields.
`Number` needs an exact decimal string pattern. The worker rejects
schemas requiring this constraint on [Gemini](https://ai.google.dev/gemini-api/docs/structured-output)
before sending the input. This includes a `Number` nested in a list or
record. Check the schema and model before deploying to a custom server.

Allow up to 10 levels including the result envelope, 5,000 properties,
eight files totalling 8 MiB, 16 MiB for the encoded request, 2 MiB for
the entire response and 4,096 generated tokens. Providers can impose
lower limits. Both OpenAI protocols also limit the combined length of
[property names](https://developers.openai.com/api/docs/guides/structured-outputs)
to 120,000 Unicode code points, including nested records. Usage counts may be unavailable. A valid response can
still be factually wrong.

- Route `ai_refusal` to manual review for explicit refusals and safety blocks.
- Route `ai_failure` for unsupported data, invalid replies, truncation,
  authentication errors and rate limits. Inspect the reason and status.
- Route `ai_uncertain` for a timeout, dropped reply or ambiguous server
  failure. Reconcile it before resubmitting. The worker never retries
  automatically. A new invocation can incur a second charge.

## What has been verified

All five rows above have **simulated** request and response coverage with
model ID `synthetic-1`. Both OpenAI paths also have simulations for a
custom HTTPS origin and anonymous HTTP loopback. **Live verification is
unavailable for every row in this guide.** No model quality, quota, regional
availability or account access is implied.

The offline tests `documented_protocols_send_exact_requests` and
`finish_reasons_and_approved_custom_origins` check the API paths, headers,
inline parts, schemas, completion, refusal and truncation.
`schema_and_media_limits_fail_before_disclosure` checks rejected inputs.
`anonymous_loopback_is_explicit_and_credential_free` checks both local paths.

## Optional single-provider check

This step is for an operator who already has approved access. Skip it
for offline development. It makes **one real, potentially billable call**
with an empty input, a fixed request for the word `ok`, no files, a
64-token output ceiling and a 20-second timeout for the standard providers.
The [Bedrock check](enterprise.md#check-the-deployment) allows 120 seconds for schema compilation.

1. Prepare a separate private dotenv file. Start with one of the above
   configurations. Replace `BLKIT_AI_TRIAGE_` with `BLKIT_AI_VERIFY_`,
   retain `BLKIT_AI_ALLOWED_ORIGINS` and select an approved model and
   dedicated validation credential. No provider variables are read from
   your shell. The worker still uses the platform TLS trust settings.
2. From the BLKit source checkout, select **one** backend. For example,
   the following invocation selects `openai`.

    ```sh
    cargo run --locked -p blkit-core --features inference-worker \
      --example verify-inference -- --live openai --env-file /private/verify.env
    ```

   To check a different provider, use its own settings file and substitute
   `anthropic`, `gemini` or `xai` for `openai`. Never put a key on the
   command line.

3. Record the date, provider, protocol, model alias and outcome privately.
   `verified` (exit 0) means just that this one request succeeded and
   returned the expected structured answer. `failed` (1) covers an
   unsuccessful attempt or unexpected result. `unverified` (2) covers
   missing opt-in, missing configuration, mismatched backend or rejected
   credentials. The check never retries. No other model or attachment
   capability is verified by this result.
