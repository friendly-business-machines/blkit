# outbound-http Specification

## Purpose

Allow a BLKit process to exchange typed data with a trusted HTTP service and handle an unavailable or ambiguous answer explicitly.

## Requirements

### Requirement: Worker destinations and credentials are controlled at deployment
Before readiness or advertisement, a worker using live transport SHALL resolve every service used by its compiled graphs from `BLKIT_HTTP_<SERVICE>_BASE_URL`, using the uppercase service name. Require an absolute HTTPS origin with optional port, no user information, query or fragment and no path beyond an optional trailing slash. Its normalized origin SHALL be listed in `BLKIT_HTTP_ALLOWED_ORIGINS`. Join only the validated request path to it. Verify TLS and disable redirects. A bearer service SHALL use its own `BLKIT_HTTP_<SERVICE>_TOKEN_FILE` and require `BLKIT_HTTP_<SERVICE>_ORIGIN` to match the base origin. Anonymous services SHALL send no credentials.

Process settings SHALL override an explicitly selected environment file by name. Workers SHALL NOT discover a file automatically, infer an environment, substitute another service or supply a production default. Missing or invalid required values SHALL prevent startup. API-only roles SHALL ignore these settings. Generated diagnostics and logs SHALL exclude credential material, URLs, query values, headers and raw payloads. Secrets SHALL NOT enter generated code, persisted process state or public metadata.

#### Scenario: One executable in two deployments
- **WHEN** the same compiled worker starts with separate staging and production settings for `carrier`
- **THEN** each sends requests to its configured origin with the same declared path and payload mapping, using only that deployment's credentials

#### Scenario: Origin or credential mismatch
- **WHEN** the effective base is missing, invalid, disallowed, disagrees with the credential origin or has no required readable token
- **THEN** the worker refuses startup before taking work and identifies the configuration field without printing its value or calling a fallback

#### Scenario: Explicit selection
- **WHEN** an operator selects a file and supplies a different base URL in the environment
- **THEN** the effective environment value is validated against the allowlist and credential origin, and unselected files have no effect

#### Scenario: A service redirects
- **WHEN** the allowed service replies with a redirect
- **THEN** no follow-up request is sent and no credential reaches the redirect target

#### Scenario: Untrusted certificate
- **WHEN** the remote certificate cannot be verified for the destination
- **THEN** the worker rejects the connection without sending HTTP credentials or falling back to plaintext

#### Scenario: Diagnostic isolation
- **WHEN** a provider echoes a sensitive sentinel in an error body or header
- **THEN** it and the configured token are absent from stored errors, public diagnostics and all configured log outputs

### Requirement: HTTP payloads follow declared types
GET SHALL encode each mapped query key and value independently. POST SHALL send a JSON object using the declared mapping. The supported values SHALL be Bool, String, Number, lists, named dictionaries and nullable forms of these using BLKit JSON conventions, including decimal strings. Only a 2xx response with a JSON media type, one complete JSON value and an exact match to the declared type SHALL publish a result. The worker SHALL enforce a 1 MiB limit on both encoded JSON bodies and streamed response bytes, and an 8 KiB limit on the encoded URL, including query.

#### Scenario: Encode and validate a quote
- **WHEN** a POST maps postcode and weight to destination and weight and receives a valid quote
- **THEN** the request preserves the postcode string and decimal precision, and the next node receives the typed quote

#### Scenario: Query data remains data
- **WHEN** a GET value contains spaces, Unicode, ampersands or equals signs
- **THEN** the service receives the original single value at the declared key and no extra parameters

#### Scenario: Invalid response
- **WHEN** a 2xx response is empty, non-JSON, malformed, contains duplicate object keys, has extra or missing record fields, or contains a value of the wrong type
- **THEN** no success value is published and the node classifies the result by method and effect certainty

#### Scenario: Size limits
- **WHEN** a request exceeds its encoded limit or a response crosses its limit without a Content-Length
- **THEN** the worker rejects the request before sending or stops reading the response at the limit and produces no success value

### Requirement: Call outcomes are explicit and bounded
A call SHALL have a positive per-attempt timeout covering connection through response processing, defaulting to 10 seconds and capped by applicable process deadlines. GET failures and definite rejections SHALL select `http_failure` when retries end. A POST whose effect is unknown SHALL select `uncertain`, including lost replies, timeouts after possible transmission, 408, 5xx and unusable 2xx responses. A prior unresolved effect SHALL remain uncertain unless the provider resolves it. The diagnostic ports SHALL provide a documented reason code and the received HTTP status or null. Unhandled outcomes SHALL fail execution with sanitized diagnostics.

#### Scenario: Client rejection
- **WHEN** the provider returns 422 for the first attempt
- **THEN** the failure route observes reason `http_status` and status 422 without a retry or response payload

#### Scenario: Missing response
- **WHEN** the attempt times out awaiting a response and no retry is allowed
- **THEN** a GET takes the failure route and a POST takes the uncertain route with reason `timeout` and null status

#### Scenario: Malformed POST success
- **WHEN** a POST returns 201 with an invalid quote
- **THEN** the uncertain route observes reason `invalid_response` and status 201, and cannot read a quote

#### Scenario: Execution deadline takes precedence
- **WHEN** the process is cancelled or its deadline expires before the HTTP outcome commits
- **THEN** the applicable process control outcome wins and neither HTTP handler runs

### Requirement: Offline HTTP fixtures
`blkit run --mock [PROJECT_DIR]` SHALL launch an isolated local application on loopback from the project's source with a mock-only transport. It SHALL require no real endpoint, credential, PostgreSQL or cloud configuration. It SHALL NOT resolve provider names over the network, read live token files, send live requests or fall back to live transport under any circumstances. The CLI SHALL report the local address and mock mode. Normal generated executables SHALL have no runtime switch to enable mocks.

#### Scenario: Interactive development
- **WHEN** a developer starts mock mode with a matching fixture and submits two instances to the local API
- **THEN** both use fresh mock state and the usual process endpoints, without reaching a configured live service even if its credentials are present

#### Scenario: Unmatched or ambiguous input
- **WHEN** no fixture or more than one fixture matches, or the selected sequence has run out
- **THEN** execution fails with an identifiable fixture error, no live send and no HTTP handler or process retry that could hide the error

### Requirement: Mocks exercise the production response contract
A mock SHALL match a specific HTTP peer in its namespace and version by typed equality of all listed input fields. Omitted fields are unconstrained. The compiler SHALL reject unknown nodes, unknown inputs, empty matchers on peers with inputs, duplicate fields and invalid literal types. A fixture SHALL supply an ordered sequence of HTTP status and JSON or raw response, timeout or connection failure events with optional delays. Each attempted send SHALL consume one event and record the peer, matched fixture, typed inputs and attempt ordinal for assertions. Concurrent matches against a shared sequence SHALL fail explicitly if their ordering would affect the responses.

#### Scenario: Validate a matcher
- **WHEN** a fixture supplies text for a Number input or matches a decision task
- **THEN** the developer command reports the source location before starting the application

#### Scenario: Three sends
- **WHEN** a matching fixture yields 503, 503 and a valid 200 under an eligible retry policy
- **THEN** exactly three sends are recorded in order and the normal typed success binding is available

#### Scenario: Simulated invalid result
- **WHEN** a fixture returns an invalid JSON body, an incompatible success shape, a delayed response exceeding timeout or a transport error
- **THEN** the same decoder, time limits, retry rules, failure and uncertainty routes apply as for a live call
