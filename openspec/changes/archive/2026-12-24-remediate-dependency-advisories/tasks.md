# Tasks

## 1. Refresh the locked workspace

- [x] 1.1 Capture the current `mise run audit` result and update
  `serde_json` and `tokio` to the design targets. Verify the resolved
  versions and run the core `multipart` and `multipart_routes` integration
  tests with all features, checking that the expected tests ran.
- [x] 1.2 Update `rustls`, `rustls-webpki`, `ctutils` and `url`. Check
  `git diff -- Cargo.lock` and `cargo tree --workspace --all-features --locked`
  for the combined resolution. Justify every transitive change and run
  the core `postgres_store::tls_tests` with all features, including rejection
  cases.

## 2. Confirm the result across builds

- [x] 2.1 Rerun `mise run audit`. Confirm all eleven IDs in the design table
  are absent, bans and sources pass and no new findings are introduced.
  Record the actual exit status, residual advisories and warnings, and
  consumer update guidance in the change handoff. Keep audit policy intact.
- [x] 2.2 Run `mise run lint`, `mise run lint-features`, `mise run test-local`
  and `mise run test-generated`. Verify the CLI project tests for lockfile
  preservation and explicit updates pass. Complete the full workspace
  command in AGENTS.md with containers and confirm remote PostgreSQL
  and attachment coverage.

## 3. Independent review

- [x] 3.1 Obtain four independent read-only reviews of the same completed
  diff, one each using `.agents/reviews/review-rust-project/SKILL.md`,
  `.agents/reviews/review-rust-microsoft/SKILL.md`,
  `.agents/reviews/review-rust-google/SKILL.md` and
  `.agents/reviews/rust-skills/SKILL.md`. Keep reviewers blind to one
  another's findings. The parent must adjudicate each finding and
  disagreement against the code and sources, record decisions and reasons,
  implement accepted fixes and re-verify affected work. Check this task
  only after all four reviews, decisions, fixes and verification results
  are accounted for.
