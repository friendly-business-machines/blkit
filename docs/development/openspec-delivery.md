# OpenSpec delivery

Use `experiment-01` on `origin` for both the base and destination of every
BLKit change. Keep Git steps here and use the native OpenSpec workflows
and artifact templates unchanged. An explicit apply or resume request
authorizes delivery through cleanup unless the user limits the scope.
Standalone planning, verification or sync requests stay within their scope.

## Propose and resume

1. Resolve the change name before writing. Check `git worktree list`, local
   branches and remote heads. For a new change, fetch `origin/experiment-01`
   and create a sibling worktree from the fetched commit. For example, with
   `name` set to the OpenSpec change name, run these commands from the
   primary checkout.

   ```sh
   git fetch origin refs/heads/experiment-01:refs/remotes/origin/experiment-01
   git worktree add --no-track -b "feature/$name" "../blkit-$name" origin/experiment-01
   ```

2. For an existing change, locate its worktree before listing changes.
   Reuse it or restore it from the matching local or remote feature branch.
   Fetch that branch explicitly in single-branch clones. Never reset an
   existing branch or copy uncommitted work from the primary checkout.
3. Run OpenSpec, Git, edits, tests and reviews from the feature worktree.
   Confirm the OpenSpec root belongs to it before creating the change.
   Reuse the primary checkout's absolute Cargo target via `CARGO_TARGET_DIR`.
4. Create the proposal, design, delta specs and tasks there. Validate the
   change, commit its artifacts and push `HEAD:refs/heads/feature/<name>`
   to `origin`. Report the branch and worktree path and wait for explicit
   apply. Commit and push subsequent proposal updates there too.

## Apply and verify

1. Test each task, update its checkbox and commit each coherent working
   increment. Group tightly coupled tasks. Push checkpoints to the feature
   branch and record the last pushed commit. Stage only change-owned paths.
2. Follow the [quality and review requirements](../../AGENTS.md#code-quality).
   Review the entire change since its branch point, including committed
   work. Complete required reviews and commit any fixes.
3. Always run `openspec-verify-change` (Pi `/opsx-verify`) for this change.
   Finish the read-only report, fix every CRITICAL and WARNING finding,
   commit, retest and repeat verification until neither remains. Resolve
   missing evidence for applicable checks. Suggestions are advisory.

## Integrate and publish

1. Fetch and rebase the clean feature branch onto the latest
   `origin/experiment-01`. Resolve integration issues, preserving both
   changes. Recheck affected work and repeat verification after integration
   changes. Complete full verification on the integrated implementation.
   Record the base and verified pre-sync commit IDs.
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
6. Confirm both feature refs and the worktree are gone. Report the squash
   commit, archive path and verification results. If publication fails or
   cannot be confirmed, retain the feature branch and worktree for recovery.
