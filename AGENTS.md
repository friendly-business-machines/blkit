# Agent workflow

- **Code retrieval:** Prefer `fd` for paths, `rg` for text, `ast-grep` for
  Rust patterns, and Serena (when available) for outlines, definitions, and
  references. Start with relevant symbols and expand as needed. Check `.bl`
  fixtures, macros, and generated Rust strings with `rg` because semantic
  references can miss them. For dependency questions, filter `cargo tree`
  or `cargo metadata --format-version 1` to the relevant packages and features.
- **Optional Rust checks:** For public API changes, use
  `cargo semver-checks -p blkit-core --baseline-rev <base> --default-features`
  and include affected features with `--features`. Treat `cargo machete --json --skip-target-dir`
  as advisory. Check stderr, crate aliases, generated code and shared test
  helpers before removing dependencies. For unfamiliar public APIs, use the
  standalone CLI `rust-docs-mcp call get_item --params` with the crate,
  version from `Cargo.lock` and item path as JSON. No MCP server is needed.
- **Command output:** Start with `git status --short`, `git log --oneline`,
  `git diff --stat`, or `rg -l` for an overview. Use `rtk` only for optional
  previews. It can omit matches, hunks, and diagnostic details. Use native
  output for review and exact searches. For verbose checks, save the complete
  log locally, preserve the original exit status, and inspect failures in
  context. Keep required verification commands unchanged.
- **Explicit slash-command requests** select the named workflow even when the
  command appears inside a sentence (for example, “Please continue to
  `/opsx-apply add-business-language-tables`”). If its prompt has not been
  expanded into the message, locate and read the actual prompt template
  (project templates live in `.pi/prompts/<command>.md`) before choosing an
  execution method or acting. Follow that prompt; do not infer its behavior
  from its name or substitute a similar skill or command. If the template
  cannot be found, ask rather than silently falling back. Mere discussion of
  a command is not a request to execute it.
- **OpenSpec** owns requirements and change artifacts for the project itself.
  For non-trivial project changes, start with `openspec` (in Pi, `/opsx-propose`)
  and treat the approved change in `openspec/changes/` as the planning source
  of truth. When asked to begin or continue implementation, work through every
  remaining approved task; a passing milestone is not a stopping point. Stop
  only on completion, an actual blocker requiring a decision, or user direction.
  Do not use OpenSpec for developer tooling, agent instructions, skills, or
  other development-workflow changes.
- **Execution autonomy after approval:** Approval of an OpenSpec change
  authorizes the implementation, debugging, review fixes, caller updates,
  fixture corrections, and verification reasonably necessary to satisfy it.
  A failed test or build is normally work to resolve, not a permission boundary:
  diagnose the cause, make the smallest justified in-scope correction, and verify
  it. Tests may be corrected to reflect the approved contract, but required
  behavior, coverage, and safety assertions must not be weakened or bypassed.
  Ask the user only when progress requires changing requirements, choosing a
  material architectural trade-off, performing a destructive or externally
  consequential action, exceeding an explicit resource/cost limit, or resolving
  a genuinely ambiguous decision. The parent owns routine repair decisions.
  Agent-written briefs must not introduce stricter user-approval gates without
  a concrete reason; bound delegated workers and resolve routine adjustments in
  the parent. Continue through ordinary repair/review cycles. Repeated failure
  requires reassessing the diagnosis, not blind retries or automatically asking
  the user to manage the next attempt. Automate preservation checks and keep
  concise change/result handoffs; do not require user-approved exact-edit
  packets for routine repairs. Keep unrelated-work preservation, security,
  resource guards, required verification/review, and publication restrictions.
- **Workflow deadlines:** Use four hours (`options.timeoutMs: 14400000`) for
  subagent runs and workflows unless the user specifies otherwise. Pass the
  deadline explicitly: runner defaults do not bound async composite workflows.
  For async single-agent runs, request a checkpoint ten minutes before the
  deadline (`options.checkpointBeforeDeadlineMs: 600000`). Deadlines bound
  individual executions, not permission to finish an approved task. Checkpoint
  when a run ends; a subsequent user instruction to continue authorizes a fresh
  run under the default timeout unless an explicit overall deadline or spending
  cap applies. Time between runs does not consume the next run's budget. Keep
  individual test-command timeouts and disk/resource safeguards unchanged.
- **Superpowers** owns the engineering method: clarification, design review,
  TDD, and implementation discipline. Do not create a second competing plan
  when OpenSpec already has one; use its artifacts as the input.
- **pi-subagents** keeps implementation detail out of the parent context.
  Delegate substantial implementation, debugging, and verification to bounded
  workers by default, including sequential review-fix passes. Coupled files
  belong to one worker; delegation does not require parallelism. Keep one source
  writer per worktree. The parent retains the overall approved plan, OpenSpec
  artifacts, progress ledger, authority decisions, review adjudication, and final
  acceptance. Require durable worker handoffs with changed paths, verification
  evidence, remaining work, and blockers; use a fresh independent reviewer after
  implementation. Trivial edits and parent-owned coordination artifacts may stay
  inline; otherwise use inline implementation only at the user's direction.
  Report delegation failures rather than silently falling back, and do not let a
  temporary inline takeover become the default for later passes.
- **Ponytail** owns implementation economy. After understanding the task,
  prefer no change, existing code, standard-library or native features,
  installed dependencies, and finally the smallest correct diff. It may
  challenge unapproved scope, but must not override approved OpenSpec
  requirements, required artifact/output contracts, or Superpowers' TDD,
  verification, safety, and review discipline.
- Do not use or reintroduce `pi-plan`; it has been removed. Avoid overlapping
  planning/task systems unless a tool is explicitly needed by the active
  workflow.
- **Docker blockers require evidence.** Before declaring Docker unavailable or
  recommending a restart, inspect `.devcontainer/container-startup/entrypoint.sh`
  and the selected devcontainer configuration. Check the configured endpoint,
  permissions, local `/var/run/docker.sock`, mounted `/var/run/docker-host.sock`
  when present, and proxy process; use permitted read-only pings to distinguish
  client, proxy, and host-daemon failures. A failed local connection alone does
  not establish that Docker is down. Docker Desktop's mounted host socket may be
  root-owned: a ping as `dev` can fail on permissions while the daemon is
  healthy, so test that endpoint with permitted `sudo curl --unix-socket` as
  well as testing the local proxy as `dev`, then confirm with `docker info`.
  If the host responds but the proxy is missing, use the existing recovery
  helper rather than inventing another proxy or changing host permissions. If
  the helper finds an existing local proxy socket but cannot bind, confirm
  `/var/run/docker.sock` is not itself a mount and has no live listener before
  removing that stale container-local socket and rerunning the helper. Report
  the failing boundary and evidence.

## Rust tests

- Start with the affected tests. Use `mise run test-fast` for the transpiler,
  `mise run test-local` for the container-free workspace selection, and
  `mise run test-generated [name]` separately for generated Rust. Plain
  `cargo test` at the root selects only the CLI.
- Full verification requires containers and at least a 90-minute timeout.
  Run `python3 tools/cargo-test.py test --all --workspace -- --test-threads=1`.
  Report any untested scope, including timeouts or missing services.
- Reuse one disk-backed target. The runner manages scratch space and disk limits.
  On a budget stop, inspect usage. Never switch targets to retry, clear the shared
  cache, or prune container data. Use `tools/test-support/cargo.rs` for nested
  builds and release fixture artifacts after their last use.
