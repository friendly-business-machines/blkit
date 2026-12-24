# Design

## Context

The 24 December 2026 all-feature audit at `f1bea56` reported ten
vulnerabilities, one soundness finding and two unmaintained crates.
Source and ban checks passed with 25 duplicate-version warnings. Five
yanked packages also raised warnings. An advisory match identifies a
locked version. Whether the affected code runs depends on the build
and caller.

## Goals / Non-Goals

Remove the eleven patchable findings while preserving feature selection,
TLS verification, JSON handling and the lockfile contract in `project-build`.
Keep current manifest ranges. Avoid unrelated upgrades, advisory exceptions
and changes to consumer projects.

## Decisions

Use targeted `cargo update -p <crate> --precise <version>` operations.
Each candidate resolved independently in a dry run. Confirm the combined
resolution during implementation. A broad update would make regressions
harder to attribute. The URL update also advanced `form_urlencoded` from
1.2.2 to 1.2.3 in the trial.

| Crate | Locked → target | RustSec advisories | BLKit evidence |
| --- | --- | --- | --- |
| serde_json | 1.0.151 → 1.0.157 | [0649](https://rustsec.org/advisories/RUSTSEC-2026-0649.html), [0650](https://rustsec.org/advisories/RUSTSEC-2026-0650.html), [0659](https://rustsec.org/advisories/RUSTSEC-2026-0659.html) | API builds enable `raw_value` through Axum. `server.rs` accepts `Json<Value>` and `multipart.rs` parses request JSON. No direct Map-to-RawValue or boolean map key use found. |
| rustls | 0.23.45 → 0.23.46 | [0346](https://rustsec.org/advisories/RUSTSEC-2026-0346.html), [0347](https://rustsec.org/advisories/RUSTSEC-2026-0347.html), [0348](https://rustsec.org/advisories/RUSTSEC-2026-0348.html), [0349](https://rustsec.org/advisories/RUSTSEC-2026-0349.html) | PostgreSQL uses ring in `postgres_connection.rs`. No direct session debugging or ECH setup found. Brotli was disabled. Provider and resumption paths differ across clients. |
| rustls-webpki | 0.103.15 → 0.103.16 | [0382](https://rustsec.org/advisories/RUSTSEC-2026-0382.html) | Remote PostgreSQL uses root certificates for peer verification. Retain rejection tests. |
| ctutils | 0.4.2 → 0.4.4 | [0385](https://rustsec.org/advisories/RUSTSEC-2026-0385.html) | Transitive via digest dependencies of the PostgreSQL protocol stack. |
| tokio | 1.53.1 → 1.53.3 | [0386](https://rustsec.org/advisories/RUSTSEC-2026-0386.html) | Networking is enabled. No direct BLKit use of AsyncFd found. |
| url | 2.5.8 → 2.5.9 | [0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html) | Present through storage, HTTP and telemetry dependencies. No direct origin call found. |

Keep `chrono` 0.4.45 ([0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html)) and `chrono-tz` 0.10.4 ([0555](https://rustsec.org/advisories/RUSTSEC-2026-0555.html)) visible.
Neither has a patched version in the baseline audit. Replacing them
requires separate decisions about public types and calendar behaviour.
Track yanked versions of pin-project-lite, serde, serde_core, serde_derive
and yoke-derive separately from security fixes.

## Risks / Trade-offs

- Feature unification can hide configuration-specific failures → test local
  and remote paths as well as the combined workspace.
- The audit can still exit nonzero → compare exact IDs, check sources and
  bans independently, and report each residual or new finding. Preserve
  the failing status and do not waive any required checks.
- An existing generated project may still select vulnerable versions →
  preserve its lock and tell maintainers to run `blkit update` explicitly
  and audit the resulting project.

## Migration Plan

Rebuild workspace binaries from the reviewed lockfile. If a regression
requires reverting that lockfile, report the reintroduced advisories
and prepare a corrected resolution before release.
