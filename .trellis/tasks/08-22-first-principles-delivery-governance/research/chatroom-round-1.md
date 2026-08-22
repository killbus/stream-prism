# Chatroom round 1: canonical authority and role separation

Date: 2026-08-22

## Question

Where should the single normative source for first-principles delivery
governance live, and how should workflow, skills, agent cards, and templates
divide responsibility without duplicating policy?

Each expert ran under an explicit bounded goal and remained read-only.

## Herbert Simon — bounded rationality and decision procedure

- Put normative state transitions, triggers, decision authority, and gates in
  one workflow-level governance contract.
- Skills should execute and cite rule IDs; agent cards should define only role
  authority, inputs, outputs, and termination; templates should carry evidence,
  not policy.
- Reject a general policy engine or workflow DSL and do not force Chatroom on
  every task.
- Falsifying case: the same retry rule exists in workflow, a retry skill, and a
  reviewer prompt, then evolves differently.
- Acceptance test: changing a governance rule requires one normative edit, and
  every standard scenario traces its route and verdict to that rule ID.

## Karl Popper — falsifiability and critical review

- Keep the normative SOP outside skills, role cards, and templates; workflow
  references it and owns transition semantics.
- A gate is real only if removing required evidence reliably changes
  `CONTINUE` to `BLOCK`.
- Falsifying case: a reviewer that did not inspect the exact revision, diff, or
  failure evidence still reports approval because it found no issue.
- Acceptance test: scenario tests remove one required item, observe `BLOCK`,
  restore authoritative evidence, then observe `CONTINUE` with the rejected
  claim identified.

## Elinor Ostrom — bounded authority and monitoring

- The user owns goals and irreversible authorization. The coordinator routes
  and records. Chatroom resolves unsettled judgments. Implementers do not
  self-review. The independent path reviewer may block but cannot redefine the
  goal. The completion auditor proves the final requirement set.
- Skills are entry points, agent cards are role constraints, and templates are
  instance records; all reference one normative source.
- Falsifying case: copied policy drifts across those surfaces and the
  coordinator selects the weakest version to bypass review.
- Acceptance test: missing verdicts, identity mismatches, semantic boundary
  crossings, and derived-policy drift all block the transition.

## W. Edwards Deming — system quality and variation

- Quality must be produced and evidenced at every handoff; the path reviewer
  detects drift and the completion auditor closes the evidence loop, but
  neither serves as a last-minute repair function.
- Treat retry classification as part of the system: idempotent disconnects,
  429, and selected 5xx responses use bounded retry; reproducible build,
  contract, permissions, and workflow failures enter diagnosis.
- Falsifying case: retry policy is copied four times and one worker repeatedly
  retries a deterministic failure until the release reviewer discovers it.
- Acceptance test: fixed scenario cases each derive one role, action, evidence
  set, and verdict from the same normative rule.

## Judge synthesis

### Convergence

All four experts reject policy duplication and a generic orchestration DSL.
They converge on one normative governance contract, thin execution adapters,
role-specific authority, instance-only evidence templates, falsifiable gates,
and proportional activation.

### Remaining technical distinction

The phrase "workflow is authoritative" needs refinement. The local Trellis
architecture already treats `.trellis/workflow.md` as the workflow source of
truth, while project conventions belong under `.trellis/spec/` or a
project-local skill. Repository inspection must decide whether the SOP is a
normative section of `workflow.md` or a separately versioned project-local
contract that `workflow.md` references. Both cannot independently restate the
same rules.

### Blind spots corrected by the path reviewer

- The existing `trellis-check` role is workspace-write and may self-fix, so it
  cannot double as the independent read-only path reviewer.
- The existing `dbs-chatroom` contract persists until the user exits, whereas
  this task proposes a bounded governance discussion that terminates when its
  decision scope converges. Reuse requires an explicit mode/adapter rather than
  silently changing either contract.
- Release-specific mechanisms such as exact Git SHA and annotated tags must be
  generalized to delivery identity and irreversible boundaries, then activated
  only when the task actually has those properties.
- Retry exhaustion needs a defined continuation/escalation contract; "bounded
  retry" alone does not satisfy the requirement not to bother the user for
  temporary provider failures.

### Preliminary ruling

Proceed with a single normative contract and treat every other surface as a
reference, adapter, role boundary, or evidence instance. Do not select the
exact file layout until the Trellis ownership/update model and current project
files have been audited.
