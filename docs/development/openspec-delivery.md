# OpenSpec delivery

Use `experiment-01` on `origin` for both the base and destination of every
BLKit change. Keep Git steps here and use the native OpenSpec workflows
and artifact templates unchanged. An explicit apply or resume request
authorizes delivery through cleanup unless the user limits the scope.
Standalone planning, verification or sync requests stay within their scope.

## Propose and resume

1. Resolve the change name before writing. Check `git worktree list`, local
   branches and remote heads. Use the Git-ignored `.worktree/` directory
   in the primary checkout for all new and restored worktrees. For a new
   change, set `name` to the OpenSpec change name and run these commands
   from the root of the primary checkout.

   ```sh
   path=".worktree/$name"
   git fetch origin refs/heads/experiment-01:refs/remotes/origin/experiment-01 &&
     git check-ignore -q "$path/" &&
     git worktree add --no-track -b "feature/$name" "$path" origin/experiment-01
   ```

2. For an existing change, locate its worktree before listing changes.
   Reuse it if present. Otherwise restore it at `.worktree/<change-name>`
   from the matching local or remote feature branch.
   Fetch that branch explicitly in single-branch clones. Never reset an
   existing branch or copy uncommitted work from the primary checkout.
3. Run OpenSpec, Git, edits, tests and reviews from the feature worktree.
   Confirm the OpenSpec root belongs to it before creating the change.
   Reuse the primary checkout's absolute Cargo target via `CARGO_TARGET_DIR`.
4. Create the proposal, design, delta specs and tasks there. Validate the
   change, commit its artifacts and push `HEAD:refs/heads/feature/<name>`
   to `origin`. Report the branch and worktree path and wait for explicit
   apply. Commit and push subsequent proposal updates there too.

## Establish the starting baseline

Before implementation, identify the exact base commit. Keep a delivery
record outside the worktree so it survives cleanup. With `CARGO_TARGET_DIR`
set to the primary checkout's existing absolute target, run these checks in the
feature worktree. Use a fresh directory for each attempt.

```sh
base=$(git merge-base HEAD origin/experiment-01)
evidence=$(mktemp -d "${CARGO_TARGET_DIR:?}/delivery.XXXXXX") || exit 1
{
  git rev-parse "$base" HEAD 'HEAD^{tree}' HEAD:Cargo.lock
  git status --short
  rustc -Vv
  cargo -V
  python3 --version
  du -sh "$CARGO_TARGET_DIR"
  df -h "$CARGO_TARGET_DIR" .
  scripts/test-container.sh version
} >"$evidence/environment.log" 2>&1
cat "$evidence/environment.log"
```

- From the primary checkout, record [`just storage-report`](rust-tooling.md#shared-target-usage).
  Save a [storage benchmark](rust-tooling.md#storage-benchmark) alongside
  the baseline logs with `just storage-benchmark > "$evidence/storage-before.json"`.
  Compare disk headroom against the previous peak and the
  [test budgets](../reference.md#build-storage).
  At the warning threshold, report the size, age and
  ownership of old project executables. Preserve shared caches and active
  builds. Verify both the container endpoint and CLI before long runs.
- Check for a passing full workspace run on the starting code. Compare
  the previous tested revision with this base using `git diff`, including
  any changes between testing and publication. Check the lockfile, test
  command, toolchain, build settings, service versions and configuration.
  Reuse the result only if those inputs match. Record the evidence and
  explain any differences, such as an OpenSpec archive with no effect
  on tests. If evidence is missing or inputs differ, run the full command
  in [AGENTS.md](../../AGENTS.md#navigation-and-verification) on the
  clean baseline first. Resolve or report baseline failures before
  attributing a regression to the feature.
- Run `just audit` early against the baseline and record findings by
  advisory ID. Distinguish inherited findings from new ones. Resolve
  their disposition before review and repeat the audit after dependency
  changes. Keep logs free of credentials.

## Apply and verify

1. Test each task, update its checkbox and commit each coherent working
   increment. Group tightly coupled tasks. Push checkpoints to the feature
   branch and record the last pushed commit. Stage only change-owned paths.
2. Follow the [quality and review requirements](../../AGENTS.md#code-quality)
   and the [test strategy](rust-tooling.md#delivery-tests). Save the
   command, revision, working tree changes, profile, individual test names,
   exit status, elapsed time and peak target size for each verification
   run. Keep failed attempts and fixes in the delivery record. Count
   overlapping runs separately. Record the timestamped
   [Cargo timing report](rust-tooling.md#build-timings) for each test build.
   For concurrency changes, record any [stress runs](rust-tooling.md#stress-tests).
   If using the [CodeGraph trial](rust-tooling.md#optional-codegraph-trial),
   include its navigation measurements in the retro.
3. Give each required reviewer the same base and completed tip. Use fresh
   independent reviewers and keep their findings private from each other.
   Include committed changes and callers. Record the decision and reason
   for each finding, regressions added and results of affected reruns.
4. Always run `openspec-verify-change` (Pi `/opsx-verify`) for this change.
   Finish the read-only report, fix every CRITICAL and WARNING finding,
   commit, retest and repeat verification until neither remains. Resolve
   missing evidence for applicable checks. Suggestions are advisory.

## Integrate and publish

1. Fetch and rebase the clean feature branch onto the latest
   `origin/experiment-01`. Resolve integration issues, preserving both
   changes. Recheck affected work and repeat verification after integration
   changes. Run `just check-flake` on the clean rebased feature branch.
   Stop if it fails and resolve the failure before full verification.
   Check the primary target's storage report again before the full run.
   Require a passing full run before merging, even when the starting
   baseline was reused. Record the base and verified pre-sync commit IDs.
   Capture both output streams in a fresh file and record the actual
   exit status for [delivery cleanup](rust-tooling.md#delivery-cleanup).

   ```sh
   full_log="$evidence/full.log"
   (
     status=0
     just test-full >"$full_log" 2>&1 || status=$?
     printf 'cargo-test-exit=%s\n' "$status" >>"$full_log"
     exit "$status"
   )
   ```

   Stop on failure and keep the log. Use a fresh path on each retry.
2. Run `openspec-sync-specs` (Pi `/opsx-sync`) for applicable deltas, validate
   the resulting specs, then run `openspec-archive-change` (Pi
   `/opsx-archive`). Choose **Archive now** once synced. Never bypass a
   failed sync. Commit the synced specs and archive together.
3. Push the final feature tip. If rebase requires rewriting the published
   feature branch, use an explicit lease against its last known pushed
   commit. Preserve unexpected remote changes. Never force-push the base.
4. Fetch again. If the base advanced, resume from the pre-sync commit with
   the change active. Repeat integration, verification, sync, archive and
   the leased feature push. Use the new tip for landing and cleanup.
   In a clean `experiment-01` checkout, fast-forward to the verified base
   and confirm exact equality. Preserve unrelated local commits and edits.
   Run `git merge --squash feature/<name>`, check the staged tree matches
   the final feature tip, commit once and confirm the trees still match.
   Run `git push origin HEAD:refs/heads/experiment-01`.
5. Fetch and confirm the squash commit is on `origin/experiment-01`.
   Check both feature refs still match the published feature tip and
   inspect the worktree for uncommitted or ignored user files. Stop cleanup
   on any unexpected work. Delete the remote feature branch with a lease on
   that exact tip, run `git worktree remove` from outside the clean worktree,
   then delete the local branch. Squash merges may require `git branch -D`
   after confirming the unchanged tip and matching squash tree. Never
   force-remove a worktree.
6. From the primary checkout, [preview and retire obsolete BLKit
   outputs](rust-tooling.md#delivery-cleanup) using the passing full log.
   Then preview `just storage-clean` and review the verified replacements
   before applying. Record the before and after sizes or the reason for
   deferral. Preserve active builds, shared caches and other worktrees.
   Capture `just storage-benchmark --baseline "$evidence/storage-before.json" > "$evidence/storage-after.json"`.
   Record changes in total, verification and historical storage, sampled
   peak and duplicate dependency variants. Explain significant growth or
   differences in the checks run before comparing deliveries.
7. Link the tested revision and full run to the final feature tip and
   published squash commit in the delivery record. Check the intervening
   diff and note any differences for the next baseline. Summarize failures,
   rework and what would have caught them earlier.
   Confirm both feature refs and the worktree are gone. Report the squash
   commit, archive path and verification results. If publication fails or
   cannot be confirmed, retain the feature branch and worktree for recovery.
