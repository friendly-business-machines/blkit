## ADDED Requirements

### Requirement: Explicit file bindings limit inference access
An AI `Attachment` input SHALL bind a single file through `bind PEER.attachments[INDEX] -> TASK.PORT;` for a start or accepted input reply, or a named upstream generated file output. INDEX SHALL be a nonnegative zero-based integer literal. Resolve against the current instance and exact issuing activation, including repeated replies. Never accept object keys, filenames as paths or arbitrary URLs as references. Bindings SHALL preserve existing start and reply JSON shapes. Missing files, mismatched scope, unsupported content and exceeded limits SHALL prevent sending.

#### Scenario: Select one file from a reply
- **WHEN** two files accompany an input reply and only index 1 is bound
- **THEN** only the second file from that exact reply reaches inference, including after restart

#### Scenario: Forged or absent file
- **WHEN** the bound ordinal is absent or a saved file reference belongs to a different activation
- **THEN** the worker sends nothing and exposes no file from another scope

### Requirement: Generated files remain private and durable
An AI task SHALL support derived `Attachment` outputs rendered as UTF-8 text or Markdown from a validated String field, or JSON from the validated result. BLKit SHALL persist bytes privately outside the database under a worker-generated identity. Only the committed activation's typed references SHALL be bindable by later AI tasks. File bytes, paths and storage keys SHALL stay out of public results, checkpoints and events. Worker access to generated files SHALL be scoped separately from uploaded objects. Ingress metadata permissions SHALL remain unchanged.

#### Scenario: Handoff after report generation
- **WHEN** one worker commits a generated report and a second claims the instance
- **THEN** the second can bind that exact report without repeating inference or needing write access to client uploads

#### Scenario: Partial storage failure
- **WHEN** a generated object cannot be persisted
- **THEN** no dependent task observes a partial success and uncommitted objects are eligible for safe cleanup
