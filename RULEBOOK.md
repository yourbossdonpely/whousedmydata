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
