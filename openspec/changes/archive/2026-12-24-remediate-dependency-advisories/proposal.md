# Proposal

## Why

The locked workspace has 11 RustSec findings with compatible fixes across
six crates. The affected dependencies include JSON processing for HTTP
requests and certificate validation for remote connections.

## What Changes

- Refresh the workspace lockfile for `serde_json`, `rustls`,
  `rustls-webpki`, `ctutils`, `tokio` and `url`, including only required
  transitive changes.
- Verify the findings are gone without suppressions and report outstanding
  maintenance issues separately.
- Preserve supported features, public APIs, generated manifests and the
  existing explicit update workflow for consumer projects.

## Capabilities

### New Capabilities

### Modified Capabilities

## Impact

The update affects builds using BLKit's root `Cargo.lock`. Projects with
their own lockfile need an independent update and audit. Replacing the
time libraries and broader dependency cleanup are separate decisions.
