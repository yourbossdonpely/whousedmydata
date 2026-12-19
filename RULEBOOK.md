# Rulebook — WhoUsedMyData

Working rules for humans and agents contributing to this repo.

## 1. Complex-task subagent gate (mandatory)

Any task rated **complex** MUST be delegated through a subagent/workflow gate
before direct implementation:

- Complex = multi-step, multi-file, ambiguous, or touching the data model,
  auth/permissions, or public API surface.
- The gate: break the task into bounded sub-tasks, delegate each to a
  subagent with a written contract (scope, files, done criteria), then review
  and integrate results.
- Simple tasks (single-file edits, typo fixes, config tweaks) may proceed
  directly; when in doubt, gate it.

Rationale: keep large changes reviewable and prevent half-finished edits
across the tree.

## 2. Safety

- Never overwrite user files blindly; inspect first, confirm on conflict.
- Never push to a remote without explicit human approval.
- Never commit secrets, tokens, or personal data.

## 3. Quality

- Match existing code style and reuse established helpers.
- Verify with the repo's own tests/builds before reporting done.
- Update docs (`README.md`, `app/PLAN.md`) when behavior or schema changes.

## 4. Always-commit gate (mandatory)

- Commit finished work locally without asking. A completed task, fix,
  feature, or docs update ends in a commit on the current branch — never
  leave work uncommitted waiting for instructions.
- Pushes and releases still need explicit human approval per release
  ("do the release" authorizes that release only).
- Tag releases as `vX.Y.Z`, matching `app/package.json`,
  `app/src-tauri/Cargo.toml`, and `tauri.conf.json`, when a release
  is requested.

## 5. Commit-grouping gate (mandatory)

- Commit after each coherent group of changes: one feature, one fix,
  or one docs unit per commit. No mega-commits mixing unrelated work,
  no per-keystroke micro-commits.
- Each commit must leave the tree green (repo gates pass) or say
  plainly in its message what is still red and why.

## 6. Release gate (mandatory)

- Major changes ship a release: bump all three manifests, tag, push,
  and publish installers for every OS — Windows first, then macOS
  and Linux together — through the CI release workflow.
- The app carries in-place upgrades (auto-check, in-app download,
  restart-to-install), so every release must include valid updater
  artifacts (`latest.json` + signatures), never a bare tag.
