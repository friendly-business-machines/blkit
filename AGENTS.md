# BLKit development

## Project changes

Use OpenSpec for non-trivial Rust project changes. Keep developer tooling,
agent instructions, skills and workflow changes outside OpenSpec. Use the
approved change in `openspec/changes/` as the plan and its `tasks.md` for
progress.

Follow [OpenSpec delivery](docs/development/openspec-delivery.md) before
creating or selecting a change. Create each feature worktree from
`origin/experiment-01` at `.worktree/<change-name>` inside the primary
checkout. Commit and push the proposal, then wait for explicit apply.
When asked to implement or resume, complete all remaining
tasks with regular commits. Continue through verification and fixes,
rebase, sync, archive, squash merge and push to `experiment-01`. Confirm
publication before removing the worktree and both feature branches.

Follow explicit slash commands even within a sentence. If unexpanded, read
the named prompt before acting (`.pi/prompts/<command>.md` for `/opsx-*`).
Ask if missing. Discussion alone does not invoke a command.

Refresh Codex skills with `just openspec-codex` and native Pi prompts
with `just openspec-pi`. Both use `.config/openspec/config.json`.

## Execution and delegation

The primary agent implements, debugs, tests and resolves review findings
directly by default. Prefer the smallest complete change using existing
code and conventions. Start behaviour changes with a failing test.
Preserve unrelated work, required behaviour, coverage and safety assertions.

Approval covers routine repairs, caller updates and fixture corrections.
During OpenSpec apply, diagnose and repair ordinary build and test failures
before treating an error as a blocker. Respect blocked workflow states.
Escalate genuine ambiguity, requirement changes, material architectural
decisions, explicit resource or cost limits, and destructive or external
actions outside the authorized delivery steps.

Delegate for independent judgment, parallel investigation or context
isolation. Give each agent a clear objective, scope and acceptance criteria.
Keep coupled changes together and one source writer per worktree. Keep
handoffs concise and checkpoint interrupted work. Use fresh independent
reviewers and satisfy every review required by the approved change.

## Code quality

- Run targeted tests for each implementation task. Run workspace-wide
  checks early only when the change warrants it.
- After the last implementation task, run `just check-flake`, `just lint`,
  `just test-local` and the applicable checks in
  [Rust tooling](docs/development/rust-tooling.md).
  Resolve failures before independent review.
- After review fixes, rerun affected checks.
- Complete required full verification before final acceptance.

## Navigation and verification

Run `./setup-dev-env.sh` once from the checkout root. Run developer commands
there in the project's pinned Nix environment. Outside that shell, prefix
each command with `nix develop --no-update-lock-file -c`, for example
`nix develop --no-update-lock-file -c just lint`. Inside the project shell,
run commands directly, for example `just lint`. Include
`--no-update-lock-file` on each separate Nix command that evaluates the
project flake unless intentionally updating the lockfile. See
[Rust tooling](docs/development/rust-tooling.md).

Start with `git status --short`. Prefer `fd`, `rg`, `ast-grep` and Serena
when available. Check macros, generated Rust strings and `.bl` fixtures
with `rg`. Use native output for exact searches and review. Save verbose
logs locally, retain exit statuses and inspect failures in context.

Use `just test-fast` for the transpiler,
`just test-local` for container-free workspace tests and
`just test-generated [name]` separately for generated Rust. Root
`cargo test` selects only the CLI.

Full verification requires containers and a timeout of at least 90 minutes.
Run `python3 tools/cargo-test.py test --all --workspace -- --test-threads=1`.
Follow [Docker troubleshooting](docs/development/docker-troubleshooting.md)
before declaring a blocker. Report untested scope and timeouts.

Reuse one disk-backed target. On budget stops, inspect usage. Never switch
targets to retry, clear shared caches or prune container data. Use
`tools/test-support/cargo.rs` for nested builds and release fixture artifacts
after their last use.
