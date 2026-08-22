# Persistent path review: planning gate

Date: 2026-08-22
Role: task-wide independent read-only path reviewer

## Final planning verdict

`CONTINUE` to final user planning review. `task.py start` remains unauthorized
until the user explicitly approves the final summary in a subsequent message.

## Evidence

- The PRD distinguishes repository-verifiable facts, task/journal testimony,
  and remote facts not freshly verified.
- The design separates Trellis base-lifecycle authority from one project-owned
  governance-overlay authority. The surface audit proves the corresponding
  managed/project-owned file boundaries.
- Activation is proportional: routine implement/check handoff and ordinary
  reversible commits do not trigger governance; material cross-boundary
  inference, continuity risk, external side effects, and irreversibility do.
- Coordinator, bounded expert, implementer, checker, persistent path reviewer,
  and completion auditor have non-substitutable authority, output, and
  termination contracts, including explicit goal-mode identity.
- Transient retry uses bounded attempt windows and persistent
  `WAIT_RETRY(resume_at)` continuation. Window exhaustion is not `BLOCK`,
  `DENY`, or a reason to ask the user to repair provider/network failure.
- The supported runtime boundary is explicit; repository policy does not claim
  it can restart a disconnected main host conversation.
- Planned validation is durable and falsifiable: a committed lightweight
  validator, structured fixtures, actual positive/negative scenario evidence,
  and missing-evidence mutation tests.
- Local verification is lightweight, temporary files are limited to `./tmp`,
  and the staged-file gate excludes unrelated bootstrap/task files.
- `task.py validate` passes with five real existing entries in each context
  manifest.

## Implementation watchpoints

1. Amend both the relevant workflow phase body and matching
   `[workflow-state:*]` blocks, but only with canonical path/rule references;
   do not copy governance policy into the managed workflow.
2. Use bounded native workers or channel goals for Chatroom review. Do not
   silently inherit the existing `dbs-chatroom` "until user exits" lifecycle.
3. Make the validator check topology and retained evidence rather than copying
   expected labels into a tautological evaluator. Record actual positive and
   negative scenario exercises in `research/scenario-validation.md`.
4. Treat `.trellis/workflow.md` as the only intended managed-file divergence.
   Do not stage existing unrelated Trellis bootstrap files.

## Path result

No TLS, product-code, release-fix, compatibility, or upstream-Trellis scope
drift was found. Planning is ready for the user review gate.
