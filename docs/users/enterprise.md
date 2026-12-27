# Deploy inference on Azure or AWS

Run the [offline classification example](ai.md) first. Its `triage` service
takes one support message and returns a typed label. Run `blkit test` in
that project. The scripted cases need no cloud settings, subscription or
model. Keep the same process and compiled worker when you move to a cloud
deployment.

## Choose one binding per service

Mount a private settings file outside the project and pass its path with
`--env-file` to the combined server or split worker. Process environment
settings override the file. Empty overrides are errors. The API in a split
deployment needs no inference credentials. Give object storage and
inference separate credentials and permissions. Mount a distinct credential
file for each service. When rotating files, keep all active mounts readable
and avoid links between services.

The examples use fictitious names. Replace them with approved values.
The worker checks the configuration locally before accepting work. A
successful start does not establish model availability or tenant permissions.
Only the configured host receives the prompt, schema, bound values and
selected file content. Keep sensitive data out of field names and review
the provider's retention and data residency terms.

### Azure OpenAI

```dotenv
BLKIT_AI_ALLOWED_ORIGINS=https://sample.openai.azure.com
BLKIT_AI_TRIAGE_BACKEND=azure_openai
BLKIT_AI_TRIAGE_ORIGIN=https://sample.openai.azure.com
BLKIT_AI_TRIAGE_MODEL=inference-west
BLKIT_AI_TRIAGE_AUTH=api_key
BLKIT_AI_TRIAGE_KEY_ORIGIN=https://sample.openai.azure.com
BLKIT_AI_TRIAGE_KEY_FILE=/run/secrets/triage-azure
```

`MODEL` names a deployment on this resource. The key file holds only the
API key. To use a pre-issued Microsoft Entra access token, set
`BLKIT_AI_TRIAGE_AUTH=entra_token` and mount the raw token without a
`Bearer` prefix. Never supply both. Match `KEY_ORIGIN` to the approved
resource. BLKit does not perform interactive sign-in or token refresh.

### Amazon Bedrock

```dotenv
BLKIT_AI_ALLOWED_ORIGINS=https://bedrock-runtime.us-east-1.amazonaws.com
BLKIT_AI_TRIAGE_BACKEND=bedrock
BLKIT_AI_TRIAGE_ORIGIN=https://bedrock-runtime.us-east-1.amazonaws.com
BLKIT_AI_TRIAGE_REGION=us-east-1
BLKIT_AI_TRIAGE_MODEL=anthropic.claude-example-v1:0
BLKIT_AI_TRIAGE_ALLOWED_MODELS=anthropic.claude-example-v1:0
BLKIT_AI_TRIAGE_AUTH=sigv4
BLKIT_AI_TRIAGE_CREDENTIALS_FILE=/run/secrets/triage-bedrock.json
```

Select a foundation model that supports direct regional inference and
structured output. Include its exact ID in the comma-separated
`ALLOWED_MODELS` list. Use a commercial AWS region and its matching
regional runtime endpoint. Cross-region profiles, ARNs, global inference
and custom endpoints are excluded.

Mount a JSON object with string fields `access_key_id` and
`secret_access_key`. Temporary credentials also require `session_token`
and `expires_at` together. Use an RFC 3339 timestamp with a time zone.
The worker reads only this document for signing. It never consults a
developer profile, instance metadata or the storage client's credentials.

## Limit Azure access and spending

For Entra access, grant the inference identity
[Cognitive Services OpenAI User](https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/role-based-access-control)
at the narrowest suitable resource scope. Keep resource administration and
key management outside the worker. With key authentication, restrict file
access to this deployment. Rotate by replacing the complete file atomically
before expiry. Fresh requests read the replacement. An expired or missing
credential takes the failure route without trying another identity.

The [Azure Responses API](https://learn.microsoft.com/en-us/azure/ai-foundry/openai/how-to/responses)
receives one request at `/openai/v1/responses` per eligible activation.
BLKit sets `store=false` and requests structured output without tools.
Choose a deployment that supports that combination. BLKit limits Azure
schemas to five levels and 100 properties. It rejects `Number` because its
exact decimal pattern is outside the supported Azure subset. Text inputs
are enabled by default. Set `BLKIT_AI_TRIAGE_MEDIA=images,pdf` only after
verifying inline JPEG, PNG and PDF support with structured responses.

Set a quota on the deployment and monitor spending. Review the number
of tasks and loop iterations and allow for up to 4,096 output tokens
per inference. A dropped reply can still incur charges.

## Limit Bedrock access and spending

Grant the signing principal
[`bedrock:InvokeModel`](https://docs.aws.amazon.com/bedrock/latest/userguide/security_iam_id-based-policy-examples.html)
only for the approved regional model resources. For example, replace
`<region>` and `<model-id>` in
`arn:aws:bedrock:<region>::foundation-model/<model-id>`. Use a separate
provisioner to rotate the entire credential document atomically before
the session expires. Check the worker clock. Each
[Converse request](https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html)
uses a fresh snapshot, signed for service `bedrock` in the configured
region. The worker never refreshes or retries it.

Use a model that supports
[structured output](https://docs.aws.amazon.com/bedrock/latest/userguide/structured-output.html)
with your input types. Check model availability in the selected region.
BLKit accepts regional IDs with the prefixes `amazon.`, `anthropic.`,
`cohere.`, `meta.`, `mistral.`, `openai.` and `qwen.`. The prefix alone
does not guarantee model support. Limit the schema to 16 nullable fields,
including nested fields. The first request with a new schema may take
longer while Bedrock prepares it. AWS recommends allowing at least 120
seconds. Set the task timeout explicitly, for example `timeout "120s";`,
and allow enough time in the enclosing process.

Set `BLKIT_AI_TRIAGE_MEDIA=images,pdf` only when the approved model supports
both. BLKit limits each image to 3,750,000 bytes and 8,000 pixels per side
and each PDF to 4,500,000 bytes, with up to five PDFs. The
[shared limits](providers.md#data-and-limits) still apply. A document
is sent inline with a generated label. It never includes a storage URL.

## Check the deployment

| Backend and API | Example deployment or model | Simulated | Live |
| --- | --- | --- | --- |
| `azure_openai` Responses v1 | `inference-west` | API key and Entra token, text, PDF and image | Unverified |
| `bedrock` Converse | `anthropic.claude-example-v1:0` | Regional signing, temporary session, text, PDF and image | Unverified |

These are synthetic simulator results. They establish request shape,
credential selection, result validation and recovery. They cannot
establish tenant access, model quality, regional availability, retention
or pricing. The offline test suite includes `azure_auth_and_rotation_on_one_resource`,
`sign_converse_with_temporary_credentials` and
`converse_returns_one_signed_typed_answer`.

For an **optional, potentially billable** check, follow the
[single-provider procedure](providers.md#optional-single-provider-check).
Make a separate private file using one example from this page. Change
`BLKIT_AI_TRIAGE_` to `BLKIT_AI_VERIFY_`, keep the origin allowlist
and use approved validation credentials and a real deployment or model.
From a BLKit source checkout, run the following for Azure. To verify AWS
instead, select `bedrock` and its own settings file.

```sh
cargo run --locked -p blkit-core --features inference-worker \
  --example verify-inference -- --live azure_openai --env-file /private/verify.env
```

One synthetic request uses no business input or files and a 64-token ceiling.
The timeout is 20 seconds for Azure and 120 seconds for Bedrock. Record the date, protocol, approved alias and
result privately. A pass covers only the selected binding. Missing access
is unverified. No account or resource is created.

## Diagnose and disable

| Symptom | Action |
| --- | --- |
| Worker rejects a setting | Compare the service prefix, destination, region and authentication mode. Remove stale environment overrides. |
| Authorization failure | Check file mounts, clock, expiry and grants on the selected resource. Keep secrets out of diagnostics. |
| Unsupported input or schema | Confirm the model supports all requested modalities and structured output together. Check the limits before resubmitting. |
| Refusal or content filter | Follow `ai_refusal` for manual review. No partial answer reaches the process. |
| Dropped reply or lost worker | Follow `ai_uncertain`. Check provider records and cost before creating any new invocation. Rotating a credential never replays a pending request. |

To disable an integration, stop admitting affected process versions, drain
their work and deploy a version that no longer references that service.
Then revoke access and remove its settings and files. Removing a required
binding on its own prevents the worker from becoming ready.
