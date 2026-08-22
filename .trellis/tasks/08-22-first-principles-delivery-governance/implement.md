# Implementation plan

## Scope guard

This task changes project governance artifacts only. It does not change
StreamPrism product code, schemas, dependencies, TLS, runtime behavior, or
release state. It does not absorb `.trellis/tasks/00-bootstrap-guidelines` or
unrelated untracked Trellis bootstrap files.

No local Cargo, Docker, ffmpeg, full-project build, or other heavyweight task is
permitted. Any temporary files must be placed under `./tmp`, never `/tmp`.

## Ordered implementation

### 1. Establish the canonical contract

- Add `.trellis/spec/guides/delivery-governance.md` as the only normative
  governance source.
- Give each normative rule a stable ID covering proportional activation, goal
  facts, boundary authority, decision routing, bounded Chatroom convergence,
  role separation, evidence gates, transient retry lifecycle, safe mutation
  replay, deterministic diagnosis, equivalent recovery, completion proof, and
  learning capture.
- State which facts require every mechanism and retain the explicit non-goals:
  no general orchestration DSL, no Chatroom on every task, no compatibility by
  default, and no automatic upstream Trellis generalization.
- Use the required workflow reference and project-local skill for
  discoverability. Do not commit the currently untracked guide index merely to
  add a link, because its other links target unrelated untracked bootstrap
  guides.

### 2. Integrate without creating a second authority

- Add a compact activation/reference section to `.trellis/workflow.md`.
- Keep Plan/Execute/Finish and Trellis status semantics unchanged.
- The section may identify when to load the governance contract; every actual
  governance rule and transition must remain in the contract and be cited by
  ID.
- Never edit `.trellis/.template-hashes.json`.

### 3. Add the thin execution adapter

- Add `.agents/skills/stream-prism-delivery-governance/SKILL.md`.
- Trigger it for ambiguous, cross-boundary, delegated, long-running,
  externally-visible, irreversible, or recovery work.
- Treat delegation as a trigger only when material multi-handoff continuity is
  at risk, and external visibility only when an external side effect or
  difficult-to-reverse identity is involved. Routine implement/check handoff
  and an ordinary reversible commit remain on the basic path.
- Require it to read the canonical contract completely before acting.
- Make it execute rule IDs and write evidence records; do not reproduce policy
  prose, retry tables, or gate conditions.
- Treat this as the current Codex/shared MVP adapter. Do not claim support for
  platform skill roots that were not implemented and checked.

### 4. Add non-overlapping role cards

- Use the existing Chatroom/native worker mechanism for bounded, goal-driven
  expert review; do not add another role card merely to rename that mechanism.
  The bounded expert terminates when its decision scope converges.
- Add `.trellis/agents/path-reviewer.md` as persistent and strictly read-only;
  its only gate output is evidence-backed `CONTINUE` or `BLOCK`.
- Add `.trellis/agents/completion-auditor.md` as a final read-only
  requirement-to-evidence auditor.
- Each card contains only authority, input, output, forbidden substitutions,
  and termination, and references canonical rule IDs.
- Require every governed dispatch to use explicit runtime goal mode when
  available and to carry active task, goal identity, bounded objective,
  acceptance, authority, and termination. Reuse the same persistent goal when
  resuming the path reviewer or a transiently interrupted agent; never replace
  it with a narrower convenience goal.
- Leave the existing write-capable `.trellis/agents/check.md` unchanged and
  explicitly prevent it from substituting for path review.

### 5. Add evidence-only templates

Add `.trellis/spec/guides/delivery-governance-template.md` containing templates
for:

- goal/fact/invariant/non-goal record;
- boundary/authority ledger;
- decision and bounded-Chatroom convergence record;
- material gate `CONTINUE/BLOCK` report;
- failure classification plus `WAIT_RETRY(resume_at)` journal;
- final requirement-to-evidence completion matrix.

The file contains blank instance fields and rule-ID references. It must not
state new defaults, policy, or transition behavior. Governed tasks copy the
template to task-local `governance.md` as evidence state.

### 6. Preserve worked evidence and validate scenarios

- Add a task-local worked example that reconstructs the v0.2.0 path while
  clearly distinguishing recorded evidence from retrospective process
  testimony.
- Add structured scenario fixtures under `tests/governance/` and a task-local
  `research/scenario-validation.md`; exercise at least:
  1. simple reversible edit;
  2. ambiguous architecture/ontology;
  3. disconnect, `429`, retryable `5xx`, and rate-limit `403`;
  4. deterministic CI/build failure;
  5. irreversible pre-delivery gate;
  6. post-verification equivalent recovery;
  7. side-effect response loss with idempotency/state read.
- For each governed scenario, remove one required evidence item and show that
  the result changes from `CONTINUE` to `BLOCK`.
- Prove that exhausted transient attempt windows yield `WAIT_RETRY(resume_at)`
  and automatic rescheduling, never `BLOCKED`, `DENY`, or a user-intervention
  request.
- Prove the supported MVP runtime can persist and resume the same goal. Model a
  runtime without scheduling as an orchestration-capability defect routed to
  platform operations, without claiming support or escalating provider
  turbulence to the user.
- Scope the supported adapter evidence to coordinator-observed Codex/native
  child retries and Trellis channel worker resume/respawn. State explicitly
  that restarting a disconnected main host conversation remains host-owned and
  is not falsely guaranteed by repository policy.

### 7. Run lightweight verification

Add `scripts/check_delivery_governance.py`, a committed standard-library-only
validator. It validates authority topology, known rule references, required
roles/templates, scenario inventory, positive/negative verdict evidence, and
goal/retry invariants. It must not implement a second policy engine or workflow
DSL.

Run only:

```bash
git diff --check
python3 scripts/check_delivery_governance.py
rg -n '^## GOV-[0-9]{2}:' .trellis/spec/guides/delivery-governance.md
rg -n 'GOV-[0-9]{2}' \
  .trellis/workflow.md \
  .agents/skills/stream-prism-delivery-governance \
  .trellis/agents \
  .trellis/spec/guides/delivery-governance-template.md \
  tests/governance
```

The committed validator must:

- extract the canonical `GOV-NN` rule-ID set;
- fail on unknown references from adapters, cards, or templates;
- fail if any non-canonical file defines a `## GOV-NN:` heading;
- verify all required role cards, template sections, and fixtures exist;
- verify each required scenario and both positive/negative verdicts are
  recorded.

Do not add a second policy evaluator or scenario DSL. The checker validates
topology and evidence completeness; it does not reinterpret the rules.

### 8. Independent gates and commit boundary

- Request the persistent path reviewer after the canonical contract, after
  integration surfaces, and before completion.
- Dispatch a separate Trellis check agent for consistency and lightweight
  validation; it may fix mechanical defects but cannot supply path approval.
- Dispatch the completion auditor only after all task acceptance criteria have
  authoritative evidence.
- Stage only this task's intended governance files. Inspect the cached name set,
  run `git diff --cached --check`, and exclude unrelated bootstrap/untracked
  files. `git diff --check` alone is insufficient for new untracked files.
- Use one cohesive governance commit, or a small docs-contract commit followed
  by a mechanical adapter/templates commit if review produces a meaningful
  boundary. Fold purely corrective follow-ups with fixup/autosquash before final
  delivery.

## Rollback points

- Before workflow integration: remove only the new project-local files.
- After workflow integration: revert the workflow reference together with the
  new governance surfaces.
- Never repair rollback by editing template hashes, deleting Trellis runtime
  state, rewriting unrelated history, or touching release tags.

## Pre-start gate

Before `task.py start`:

- PRD, design, and this plan have no unresolved user-owned decisions;
- `implement.jsonl` and `check.jsonl` contain real spec/research entries;
- current-governance-surfaces research is present;
- the persistent path reviewer returns evidence-backed `CONTINUE` for
  activation;
- the final planning summary is shown to the user; and
- only a subsequent explicit user approval authorizes implementation.
