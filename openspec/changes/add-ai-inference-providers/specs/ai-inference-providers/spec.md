## Purpose

Allow a BLKit worker to perform typed inference with an explicitly configured provider and verify the integration without live access.

## ADDED Requirements

### Requirement: Worker service configuration is explicit
Each inference-enabled worker SHALL resolve every required service from `BLKIT_AI_<SERVICE>_BACKEND`, `_MODEL` and `_ORIGIN` with uppercased service name, plus `_KEY_FILE` for authenticated backends. Origins SHALL be bare verified HTTPS origins on `BLKIT_AI_ALLOWED_ORIGINS`, restricted to the chosen provider and bound to that service's credential. Explicit Ollama loopback HTTP MAY be used without credentials. Environment settings override only an explicitly selected configuration file. Missing, ambiguous, incompatible or unsupported settings SHALL prevent readiness before any call. Never auto-discover a provider, follow redirects, silently fall back, or read credentials for unused services. API-only and mock processes SHALL ignore live configuration.

#### Scenario: Promote a release
- **WHEN** staging uses Anthropic and production uses OpenAI for the same logical service
- **THEN** the same compiled worker uses only the configured provider and model for new calls in each deployment

#### Scenario: Disallowed destination
- **WHEN** a credential is paired with another provider's origin or an Ollama endpoint uses HTTP on a non-loopback host
- **THEN** startup fails without disclosing a credential or sending a request

### Requirement: Five provider protocols support the same typed contract
Workers SHALL support `openai` via Responses, `anthropic` via Messages, `gemini` via generateContent, `xai` via Grok Responses and `ollama` via Chat. Each SHALL submit the selected model, instruction, bound data, compatible response schema and generation ceiling without agent capabilities. Require a complete final answer matching the declared output. Normalize finish state, refusal or blocking, errors and available token counts. Do not treat HTTP success alone as inference success.

#### Scenario: Provider-specific envelopes
- **WHEN** each of the five providers returns its documented completed envelope containing the same synthetic assessment
- **THEN** the same downstream Rust decision receives equivalent typed data and reported input and output counts are retained when present

#### Scenario: Incomplete answer
- **WHEN** a response reports a token limit, refusal, block, unexpected action or multiple candidate answers
- **THEN** the worker selects the corresponding exceptional route without publishing an assessment or running a tool

### Requirement: Respect model capabilities and disclosure limits
Workers SHALL support bounded text data, including UTF-8 file content, on all five backends. Supply inline images and PDFs only where the selected backend and model support them. Never silently omit data, fetch URLs, upload to a separate file service, switch models or reduce required structural constraints. Unsupported requests SHALL fail before submission. Enforce the shared one-submission budget and prohibit hidden retries, continuation requests and model installation.

#### Scenario: Unsupported document
- **WHEN** the bound invoice is a PDF and the configured adapter lacks inline PDF support
- **THEN** the failure route receives `unsupported_media` and no content leaves the worker

#### Scenario: Dropped reply
- **WHEN** a server receives the request and closes the connection before a complete reply
- **THEN** the worker selects uncertainty without sending to another endpoint or repeating the request

### Requirement: Adapter verification requires no provider account
The normal automated suite SHALL exercise the five real adapter paths against isolated local simulators with synthetic inputs and credentials. No provider traffic, user key discovery, AI CLI, cloud signup, downloaded model or running Ollama installation SHALL be required. Live checks SHALL be separate, explicitly enabled for one named backend and use only supplied validation settings. Missing access SHALL be reported as unverified and never counted as a live pass.

#### Scenario: Offline regression
- **WHEN** credentials are absent or invalid live settings are present during the standard suite
- **THEN** each simulator verifies the wire request and the suite exercises success and failure without external traffic

#### Scenario: Credential present by accident
- **WHEN** a real key exists in the environment without an explicit live-test selection
- **THEN** no live inference occurs
