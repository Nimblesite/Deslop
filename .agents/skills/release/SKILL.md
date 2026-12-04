---
name: release
description: Drives the current branch all the way to a live Deslop release — CI prep, PR, CI babysitting with root-cause fixes, squash merge, adversarial release review — and loops until the review finds no regressions, then tags and verifies the published release. Use when the user says "release", "ship a release", "get a release live", or "cut a release".
---

# Release

Get a release live. Work through every stage below in order, and loop the whole cycle until `/release-review` finds no regressions. Act autonomously: no questions, no pausing for confirmation. Stop only for an accuracy-quarantine STOP (AGENTS.md).

## The loop

```
ci-prep → submit-pr → watch CI, fix root causes → squash merge on green
   → release-review → regressions? → fix on a new branch → back to ci-prep
                    → none?       → tag → verify the published release
```

### 1. `/ci-prep`

Run the `ci-prep` skill. You may skip it only when you have high confidence the PR CI will pass: the diff is docs-only, or `make ci` passed locally on this exact HEAD. Write down why you skipped it in the PR body.

### 2. `/submit-pr`

Run the `submit-pr` skill. If the branch already has an open PR, update its body instead of opening a second one. No closing keywords (`fixes #n`, `closes #n`): issues close only after the released binaries are verified (step 7).

### 3. Watch CI and fix root causes

- **Freeze the branch first.** Register on Too Many Cooks, `lock` the branch name (e.g. `branch:chore/foo`), and `message` every active agent: "CI run in progress on <branch> — no pushes until I release the lock." Check `status` for agents already working in this repo and get an acknowledgement from each before you rely on the freeze. One stray push cancels or invalidates the run.
- Watch with `gh pr checks <pr> --watch` (or `gh run watch <run-id>`). Don't busy-poll.
- On a failure: `gh run view <run-id> --log-failed`, then find the **root cause**. Follow the `fix-bug` skill. Banned: retrying until it goes green, skipping or weakening a test, raising a threshold, adding a lint `allow`, or wrapping a step in `continue-on-error`. A flake is a bug: find the nondeterminism and remove it.
- Commit the fix while you still hold the lock, push once, and watch the new run. Release the lock and tell the other agents when CI is green.

### 4. Squash merge when green

Only when every required check is green: `gh pr merge <pr> --squash --delete-branch`. Then `git checkout main && git pull`. Never merge on a red, pending or skipped required check, and never use admin overrides.

### 5. `/release-review`

Run the `release-review` skill against `main`, including its corpus comparison. Every regression it confirms is a defect in this release.

### 6. Loop or tag

- **Regressions found:** branch off `main`, fix each one by its root cause with a pinning test (accuracy defects go through the AGENTS.md quarantine), then go back to step 1. Repeat until a review comes back clean.
- **Clean review:** pick the next version from the last tag (`gh release view --json tagName -q .tagName`): bump the minor version for features, the patch version for fixes only. Tag `main`'s HEAD and push the tag: `git tag vX.Y.Z && git push origin vX.Y.Z`. `release.yml` publishes from the tag. Watch that run exactly as in step 3, and fix any failure by its root cause.

### 7. Verify the published release

Install the **released** artefacts, not a dev build: the Marketplace VSIX, the Homebrew formula and the Scoop manifest. Check `deslop --version` and the VSIX version both report `X.Y.Z`. Run each issue's repro steps against the released binaries, and only then close the issue, with the version, steps, inputs and observed result written on the ticket.

## Pi agents: use them, never trust them

Offload bounded legwork to pi agents (fixing a batch of lint errors, extending a fixture, chasing one failing test). **You own every line they produce.**

- **Legal models only:** `zai/glm-5.4` and `kimi-coding/k3.1-pro`. Run `pi auth check --model <id>` first. A 429 or quota error means switching to the other model, not waiting.
- **Tight leash:** one narrow, file-scoped task per pi, with a `timeout`, and a log you actually read. Tell it explicitly: no commits, no pushes, no stash/reset/checkout, no `.deslop.toml` or threshold edits, no lint suppressions, never delete or weaken a test.
- **It must respond on Too Many Cooks.** Each pi registers as `PiDeslop<Task><N>`, locks every file before editing it, and posts its status there. Message it on TMC; if it doesn't answer, it's off the leash. Kill it, revert or redo its work, and relaunch with a narrower task. A pi that edits without holding the lock gets the same treatment.
- **Correct every mistake.** After each pi exits (or while it runs), read its whole diff yourself and check:
  - it compiles and passes clippy with `-D warnings`, and tsc/eslint for TS;
  - the number of test cases and assertions didn't drop (merged table-driven tests must keep every case);
  - no `#[allow]`, `.skip`, `#[ignore]` or `eslint-disable` was added, and no `unwrap_or_default()` swallows an error;
  - production behaviour is unchanged unless the task was a fix. For anything touching detection, score the same tree with the old and new binary and require the reports to be identical;
  - no stray files, and no edits outside its area.
  Fix every defect yourself before committing. Never commit a pi's output unreviewed, and never let a pi push.
- Delete each pi's TMC registration after it exits. Record model, date and result in `~/Documents/Code/PiNotes`.

## Rules

- One branch, one worktree. Commit after every step and push, except during a CI freeze, where only the lock holder pushes.
- Fix root causes only. Never back off a test, a gate or a threshold to get green.
- Never kill a VS Code process.
- Report in headlines: the PR, the merge commit, the review verdict, the tag, the release URL, and the issues verified.
