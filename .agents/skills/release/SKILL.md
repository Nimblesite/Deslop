---
name: release
description: Drives the current branch to a live Deslop release — CI prep, PR, CI babysitting with root-cause fixes, squash merge, adversarial release review — looping until the review finds no regressions, then tags and verifies the published release. Use when the user says "release", "ship a release", "get a release live", or "cut a release".
---

# Release

Run every stage in order; loop until `/release-review` is clean. Autonomous: stop only for an accuracy-quarantine STOP (AGENTS.md).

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

- **Freeze the branch.** On Too Many Cooks: `lock` the branch (`branch:<name>`), `message` every active agent (`status`) "CI run on <branch> — no pushes until I release the lock", and get each to acknowledge. A stray push invalidates the run.
- Watch with `gh pr checks <pr> --watch`; no busy-polling.
- On failure: `gh run view <run-id> --log-failed`, then fix the **root cause** via `fix-bug`. ❌ retry-until-green, skipping or weakening tests, raising thresholds, lint `allow`s, `continue-on-error`. A flake is a bug: remove the nondeterminism.
- Holding the lock, commit, push once, watch again. Release the lock and notify agents when green.

### 4. Squash merge on green

All required checks green, then `gh pr merge <pr> --squash --delete-branch` and `git checkout main && git pull`. ❌ merging red, pending or skipped checks; ❌ admin overrides.

### 5. `/release-review`

Against `main`, corpus comparison included. Every confirmed regression is a release defect.

### 6. Loop or tag

- **Regressions:** branch off `main`, fix each by root cause with a pinning test (accuracy defects follow the quarantine), return to step 1.
- **Clean:** from the last tag (`gh release view --json tagName -q .tagName`) bump minor for features, patch for fixes only. `git tag vX.Y.Z && git push origin vX.Y.Z`; `release.yml` publishes. Watch that run as in step 3.

### 7. Verify the published release

Install the **released** Marketplace VSIX, Homebrew and Scoop builds; never a dev build. Confirm `deslop --version` and the VSIX report `X.Y.Z`. Run each issue's repro against them, then close it with version, steps, inputs and observed result on the ticket.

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

- One branch, one worktree. Commit and push after every step; during a freeze only the lock holder pushes.
- Root causes only; never back off a test, gate or threshold.
- Never kill a VS Code process.
- Report headlines: PR, merge commit, review verdict, tag, release URL, issues verified.
