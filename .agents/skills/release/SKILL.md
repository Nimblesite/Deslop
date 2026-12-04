---
name: release
description: Drives the current branch to a live Deslop release — CI prep, PR, CI babysitting with root-cause fixes, squash merge, adversarial release review — looping until the review finds no regressions, then tags and verifies the published release. Use when the user says "release", "ship a release", "get a release live", or "cut a release".
---

# Release

Run every stage in order; loop until `/release-review` is clean. Autonomous: stop only for an accuracy-quarantine STOP (AGENTS.md).

🛑 **Don't stop until the release is live and verified.** Red CI, a failed review or a flaky publish is the next thing to fix, not a place to stop.

🛑 **A release is ILLEGAL if** it ships a known regression, or if its `/release-review` against the previous tag was skipped, partial, or run on a different commit from the one being tagged. Never tag until a full review of the exact `main` commit comes back clean.

```
ci-prep → submit-pr → watch CI, fix root causes → squash merge on green
   → release-review → regressions? → fix on a new branch → back to ci-prep
                    → none?       → tag → verify the published release
```

### 1. `/ci-prep`

Skip only with high confidence the PR CI will pass (docs-only diff, or `make ci` green on this exact HEAD); state why in the PR body.

### 2. `/submit-pr`

If a PR exists, update its body. No closing keywords (`fixes #n`, `closes #n`): issues close only after step 7.

### 3. Watch CI, fix root causes

- **You are release captain.** On Too Many Cooks, `lock` the branch (`branch:<name>`) and `message` every active agent (`status`): "Release in progress on <branch>. I hold the push lock. No pushes without my go." Each must acknowledge. Compliance is mandatory: if an agent pushes or doesn't acknowledge, revert its push and tell the user.
- **Enlist them.** Hand each agent a failing job, a root cause to chase, or a fix to prepare: one task each, file-locked, reported back on TMC. They commit locally and hand you the SHA; **you** review, batch and push. Only the captain pushes, once per CI run.
- Watch with `gh pr checks <pr> --watch`; no busy-polling.
- On failure: `gh run view <run-id> --log-failed`, then fix the **root cause** via `fix-bug`. ❌ retry-until-green, skipping or weakening tests, raising thresholds, lint `allow`s, `continue-on-error`.
- 🛑 **Never ignore a flake.** A flake is a bug: find the nondeterminism and remove it before merging. ❌ re-running a job until it passes; ❌ "unrelated flake" as a reason to merge.
- 🛑 **CI runs in three phases:** (1) checks: formatting, static analysis, lint and build (cached), (2) tests with coverage, in parallel on that cached build, (3) coverage checks. If the workflow mixes or skips a phase, that's a release defect: fix the workflow first.
- Holding the lock, push the batched fixes once and watch again. When green, release the lock and tell agents pushes are open.

### 4. Squash merge on green

All required checks green, then `gh pr merge <pr> --squash --delete-branch` and `git checkout main && git pull`. ❌ merging red, pending or skipped checks; ❌ admin overrides.

### 5. `/release-review`

Against `main`, corpus comparison included. Every confirmed regression is a release defect.

### 6. Loop or tag

- **Regressions:** branch off `main`, fix each by root cause with a pinning test (accuracy defects follow the quarantine), return to step 1.
- **Clean** (a full review of the exact `main` HEAD you will tag): from the last tag (`gh release view --json tagName -q .tagName`) bump minor for features, patch for fixes only. `git tag vX.Y.Z && git push origin vX.Y.Z`; `release.yml` publishes. Watch that run as in step 3.

### 7. Verify the published release

Run the `verify-release` skill: test every candidate issue against the **released** binaries, log version-stamped evidence on each issue, and close only the ones that pass.

## Pi agents: use, never trust

Offload bounded legwork (a lint batch, a fixture, one failing test). **You own every line they produce.**

- **Legal models only:** `zai/glm-5.4`, `kimi-coding/k3.1-pro`. `pi auth check --model <id>` first; on 429/quota, switch models.
- **Tight leash:** one narrow, file-scoped task per pi, run under `timeout`, log read. Forbid: commits, pushes, stash/reset/checkout, `.deslop.toml` or threshold edits, lint suppressions, deleting or weakening tests.
- **Must respond on Too Many Cooks:** registers as `PiDeslop<Task><N>`, locks each file before editing, posts status. Silent or editing unlocked = off the leash: kill it, revert or redo its work, relaunch narrower.
- **Correct every mistake.** Read its whole diff and check:
  - clippy `-D warnings`, tsc and eslint clean;
  - test cases and assertions didn't drop (table-driven merges keep every case);
  - no new `#[allow]`, `.skip`, `#[ignore]`, `eslint-disable`, or error-swallowing `unwrap_or_default()`;
  - production behaviour unchanged unless the task is a fix; for detection code, old and new binaries must score the same tree identically;
  - no stray files or edits outside its area.
  Fix every defect yourself before committing. ❌ committing unreviewed pi output; ❌ pi pushes.
- After exit: remove its TMC registration; record model, date and result in `~/Documents/Code/PiNotes`.

## Rules

- One branch, one worktree. Commit and push after every step; while a release runs, only the captain pushes.
- Root causes only; never back off a test, gate or threshold.
- Never kill a VS Code process.
- Report headlines: PR, merge commit, review verdict, tag, release URL, issues verified.
