---
name: vds4e-orchestrate
description: Split VDS4E work across parallel workers without losing or mixing changes, using a snapshot base, one worktree per worker, written task contracts, diff review and integration. Use when the user asks for parallel workers, a multi-agent wave, or delegation to another tool.
---

# VDS4E: parallel workers

For work that splits into parts with disjoint files. A change in one area is faster done directly.

## Before launching

1. Read `git status` of the main checkout. Back up existing work outside the
   repository with separate staged and unstaged binary patches and an archive
   of relevant untracked files. Review the lists and exclude credentials and
   machine-specific state before writing the backup.
2. **Make the base build.** A broken base is copied into every worktree.
3. From the repository root, set `reviewed_paths` to the absolute path of a
   NUL-separated list of reviewed repository-relative file paths. Snapshot
   those paths without changing the branch or original index. Keep
   `refs/wave/*` local.

   ```shell
   tmp=$(mktemp -d)
   GIT_INDEX_FILE="$tmp/index" git read-tree HEAD
   GIT_INDEX_FILE="$tmp/index" git --literal-pathspecs add -A \
     --pathspec-from-file="$reviewed_paths" --pathspec-file-nul
   tree=$(GIT_INDEX_FILE="$tmp/index" git write-tree)
   git update-ref refs/wave/base-1 "$(git commit-tree "$tree" -p HEAD -m 'wave base')"
   ```

4. One detached worktree per worker: `git worktree add --detach <dir> refs/wave/base-1`.
5. Assign ownership: no file has two writers. The lead alone writes the root `Cargo.*`, `schemas/`, `.github/`, ADRs, `CHANGELOG.md` and the architecture document.

## Contract per worker

```text
Task ID, base commit, worktree
Objective: the observable result
Allowed files / forbidden files
Interfaces landing in parallel: exact names, error codes and JSON shapes, copied from code
Constraints: AGENTS.md, no commits or pushes, no new dependencies
Validation commands
Report: files changed, commands with real results, unverified points, out-of-scope proposals
```

Run each worker (subagent or worker CLI) in a sandbox limited to its worktree, never with permission bypass.

## Integrate

1. Read the whole diff. Use `git -C <dir> diff --binary <base>` for indexed
   paths and inspect additions listed by `git -C <dir> ls-files --others
   --exclude-standard` separately.
2. In the main checkout, `git apply --check`, then `git apply`. Resolve conflicts by hand; never overwrite a file to make a patch fit.
3. Run it for real. Sandboxed workers cannot see the host, device nodes or a live server, and their fake-host tests pass where a real host fails.
4. Run [vds4e-precommit](../vds4e-precommit/SKILL.md) once, on the integrated tree. Do not run web tests while workers are building.
5. Remove only your own worktrees and refs, after confirming that nothing in them is unmerged. The stash stack is shared by all worktrees; do not use bare `git stash`.

## Resource-aware execution and persistent handoff

- Read [HANDOFF.md](../../../HANDOFF.md) first when resuming work; update it at the end of every wave with verified state, commits, blockers, and next actions so the next session avoids re-scanning the repository.
- Limit parallel Rust/Web builds (`CARGO_BUILD_JOBS`, `VITEST_MAX_WORKERS`) on shared hosts; never run `npm run test:run` concurrently with heavy `cargo` builds.
- Use `.agents/skills/vds4e-precommit/check.sh --changed` for bounded pre-integration validation and full `check.sh` once after integrating a wave.

Done when: every diff is reviewed, each claim is checked or listed as unverified, checks are green, earlier uncommitted work is still present, `HANDOFF.md` is updated, and the report names what was not tested. Commits, pushes, publishing and privileged tests need the requester's explicit authorization.
