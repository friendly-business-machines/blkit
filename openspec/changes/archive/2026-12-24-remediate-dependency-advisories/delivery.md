# Delivery evidence

## Locked dependencies

The all-feature locked graph contains the six versions in the design.
The only other change is `form_urlencoded` 1.2.2 → 1.2.3, the minimum
required by `url` 2.5.9. All seven changes are limited to versions and
registry checksums. Manifests, existing feature selections and audit
policy are unchanged.

## Audit comparison

`mise run audit` returned 1 both before and after the updates. All eleven
advisories in the design table disappeared. No new findings appeared.
The remaining errors are [chrono 0.4.45](https://rustsec.org/advisories/RUSTSEC-2026-0543.html)
and [chrono-tz 0.10.4](https://rustsec.org/advisories/RUSTSEC-2026-0555.html).
Both are unmaintained. Evaluate their replacements separately against
the public time types and calendar behaviour before migrating.

The warning list was unchanged. It includes 25 duplicate-version warnings
and five yanked versions (`pin-project-lite` 0.2.17, `serde`, `serde_core`
and `serde_derive` 1.0.229, and `yoke-derive` 0.8.3). The standalone
locked bans and sources check returned 0.

## Consumer projects

Existing generated projects retain their own locks. Run `blkit update`
explicitly for each project, review its generated lockfile, audit that
resolution and retest before deploying it.

## Engine test correction

The first-claim test assumed the timeout was visible 155 ms after start.
One failing row recorded the first claim at 110 ms and the deadline at
160 ms relative to queueing. The same test binary failed eight out of
ten focused runs. The test now holds the task open until it observes the
stored timeout, checks the deadline is exactly 50 ms after the first
claim, then releases the late result and checks that the timeout persists.
All 70 engine tests and ten focused repetitions passed. No production
Rust code changed.

## Worker-drain test correction

The old worker returned no result in two of three isolated runs with
180 ms leases. A diagnostic run also failed at the new worker's result.
The exact cause of these intermittent failures was not established.
The fixture now uses the adjacent drain test's 900 ms lease, waits
1,100 ms and checks for a later expiry with unchanged ownership and
generation. The old task waits up to five seconds for a signal after the new
worker finishes. The original result and backlog checks remain in place.
Five fresh PostgreSQL runs passed. Production lease settings are unchanged.

## Verification

- `mise run lint`, `mise run lint-features` and workspace Clippy passed.
- `mise run test-local` passed all 791 selected tests. Both CLI cases
  for preserving and explicitly updating generated project locks passed.
- `mise run test-generated` passed 276 tests.
- The full serial workspace command passed 1,272 tests with zero failed
  or ignored on the rebased implementation at `095f7ed`. This includes
  81 PostgreSQL harness tests, the TLS rejection and restore cases, and
  remote multipart handoff through S3-compatible storage. The run used
  the host Podman socket and Docker CLI 29.6.1.

## Independent review

Four independent read-only reviews covered `4a1a54a..5a57742`. The Rust
Project, Microsoft and Google reviewers found no actionable issues. The
parent confirmed that the synchronous waits run on blocking threads in
`runtime/scheduler.rs` and that no public APIs or unsafe code changed.

The rust-skills reviewer identified an inaccurate channel description.
Accepted and corrected above. The five-second limit applies to
`recv_timeout`. The standard channel has unbounded capacity and carries
one release signal, so no implementation change is needed. There were
no disagreements or outstanding findings.
