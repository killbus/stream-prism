# First-principles delivery governance design

## Design objective

Add a project-local, portable governance overlay to the existing Trellis task
lifecycle. The overlay must keep long-running or irreversible work aligned with
the user's outcome without redefining Trellis, making every task ceremonial, or
copying policy into prompts and templates.

## Authority topology

There are two non-overlapping sources of authority:

1. `.trellis/workflow.md` remains authoritative for the existing Trellis task
   lifecycle: Plan, Execute, Finish, task activation, and platform routing.
2. `.trellis/spec/guides/delivery-governance.md` is the sole normative source
   for the project-local governance overlay: activation, boundaries, material
   gates, role separation, failure/retry semantics, recovery, and completion
   evidence.

The workflow will contain only a short activation/reference hook to the
governance contract. It must not restate the contract. This is not competing
authority: the workflow owns base lifecycle mechanics; the governance contract
owns only the cross-cutting overlay activated within that lifecycle.

All other surfaces are derived:

| Surface | Responsibility | Must not contain |
| --- | --- | --- |
| Project-local governance skill | Detect activation, load the contract, execute referenced rules | Independent policy or copied transition tables |
| Agent role cards | Authority, required inputs, output shape, termination | Goal redefinition or alternate gate rules |
| Evidence templates | Instance facts, decisions, identities, verdicts | Normative defaults or hidden policy |
| Scenario evidence | Falsification inputs and observed/expected verdicts | New requirements not present in the contract |

Existing Trellis `implement` and `check` roles remain unchanged. In particular,
the write-capable, self-fixing check role is not an independent path reviewer.

## Proposed project-local surfaces

- `.trellis/spec/guides/delivery-governance.md`: normative contract with stable
  rule IDs.
- `.trellis/workflow.md`: minimal activation/reference hook only.
- `.agents/skills/stream-prism-delivery-governance/SKILL.md`: thin Codex/shared
  adapter that always reads the normative contract before acting.
- `.trellis/agents/path-reviewer.md`: persistent, independent, read-only path
  reviewer.
- `.trellis/agents/completion-auditor.md`: read-only requirement-to-evidence
  auditor.
- `.trellis/spec/guides/delivery-governance-template.md`: one project-owned file
  containing instance-only goal, boundary, decision, gate, failure, and
  completion templates.
- `scripts/check_delivery_governance.py` and `tests/governance/`: lightweight
  topology validator and scenario fixtures.
- Task-local `research/scenario-validation.md`: executed scenario evidence for
  this implementation, not permanent policy.

The governance-surface audit proves that `.trellis/spec/**`, the new uniquely
named skill, new role cards, `scripts/`, and `tests/` files are project-owned in
the current checkout. `.trellis/workflow.md` is Trellis-managed and hash-tracked;
its one intentional local amendment will surface through update conflict
handling. The implementation never edits `.trellis/.template-hashes.json`
manually.

## Activation model

Governance is proportional. Classification is based on observable properties,
not task labels or implementation size.

### Basic path

Use the ordinary Trellis flow when the work is local, reversible, repository-
answerable, and has no material cross-boundary ambiguity. The coordinator still
maintains requirements and evidence, but no Chatroom or persistent reviewer is
required.

### Governed path

Activate the overlay when any trigger is present:

- the user outcome or ontology is materially ambiguous;
- a decision crosses product, domain/Core, plugin, deployment, transport,
  build/CI, delivery, or downstream-validation boundaries;
- work is long-running and crosses enough independent handoffs that goal or
  evidence continuity is materially at risk;
- an action causes an external side effect, changes an immutable identity, or
  is otherwise difficult to reverse;
- recovery follows an irreversible transition;
- evidence from one boundary is being used to justify change in another.

Activation adds only the roles and gates demanded by the trigger. Chatroom is
used for unresolved material judgment; path review is used for long-running,
cross-boundary, or irreversible paths. Neither is mandatory for a simple edit.
Routine implement-to-check delegation and an ordinary reversible repository
commit do not activate the overlay by themselves.

## Governance state overlay

The overlay does not add Trellis task statuses. It records task-local governance
state alongside the normal Plan/Execute/Finish lifecycle:

```text
FRAME -> DECIDE -> AUTHORIZE -> EXECUTE -> VERIFY -> DELIVER -> COMPLETE
             |                    |          |
             +-- DIAGNOSE <-------+----------+
                         |
                         +-- WAIT_RETRY(resume_at) -- automatic resume --> prior state
```

Every material transition records:

- unchanged goal and acceptance identity;
- current delivery identity where one exists;
- authoritative inputs and evidence;
- responsible role and its bounded authority;
- explicit `CONTINUE` or `BLOCK` verdict;
- recovery or next action.

`WAIT_RETRY` is a scheduling substate, not a task failure or approval verdict.
It never changes the goal or relaxes evidence.

## Boundary contract

The task boundary ledger contains, for every relevant boundary:

- owner and user-owned authority;
- facts and invariants;
- permitted decisions;
- forbidden inferences;
- inputs and outputs;
- authoritative evidence;
- reversibility and recovery conditions.

A failure authorizes changes only inside its owning boundary unless independent
evidence proves a causal requirement across another boundary. For example, an
ARM/OpenSSL build failure may justify a build-image or dependency fix; it cannot
justify replacing the product TLS backend without separate product evidence.

## Role contracts

| Role | Trigger and authority | Required output | Termination |
| --- | --- | --- | --- |
| Coordinator | Owns routing, records, and user communication; cannot manufacture user intent | Current goal, ledger, decisions, gate requests, evidence map | Task handoff or completion |
| Governance Chatroom expert | Material judgment remains unresolved after repository research; dispatched as a bounded goal through the existing Chatroom/native worker mechanism | Explicit thesis, disagreement, falsifier, recommendation | Decision scope converges; no standing supervision |
| Implementer | Authorized plan and scoped artifacts exist | Changes plus scoped verification evidence | Implementation handoff |
| Quality checker | Changed scope requires correctness review; may self-fix mechanical defects | Findings, fixes, checks, residual risks | Check handoff |
| Path reviewer | Governed path crosses material planning/delivery/recovery gates | Read-only evidence-backed `CONTINUE/BLOCK` on alignment | Task completes or is explicitly abandoned |
| Completion auditor | All implementation and delivery work claims completion | Requirement-to-authoritative-evidence matrix and final verdict | One final verdict |

No role may substitute for another. An empty finding list, silence, or a generic
approval is not a gate verdict. The path reviewer cannot redefine the goal;
the completion auditor cannot repair missing work.

Every governed agent dispatch uses explicit goal mode where the runtime
supports it. The coordinator supplies the active task, bounded role objective,
goal identity, acceptance conditions, authority, and termination condition.
The governance expert owns a short-lived decision goal; the path reviewer owns
one persistent task-wide review goal and is resumed at material transitions
rather than replaced with unrelated reviewers. Transient retries resume the
same goal identity and do not create a smaller substitute goal. If a runtime
has no native goal identity, the task-local goal record is the portable
identity and the adapter must round-trip it unchanged.

## Failure and retry contract

### Classification

- `TRANSIENT`: disconnects, `429`, configured retryable `5xx`, and a `403`
  carrying explicit rate-limit evidence.
- `DETERMINISTIC`: reproducible code/contract/input/build/workflow failures,
  ordinary permission denial, or independently proven permanent external state.
- `UNKNOWN`: insufficient evidence; investigate without changing architecture
  or asking the user to repair provider infrastructure.

### Transient state machine

```text
ATTEMPT -> success
   |
   +-> transient -> backoff/jitter -> ATTEMPT
   |
   +-> window exhausted -> persist WAIT_RETRY(resume_at)
                              |
                              +-> cooldown/probe -> new attempt window
```

Each attempt window has bounded attempts and elapsed time, obeys `Retry-After`,
and uses a minimum cooldown plus maximum probe rate. The window budget prevents
hot loops; it is not a lifetime termination budget. Multiple exhausted windows
do not make the goal `BLOCKED` and do not trigger a user question.

Automatic resumption requires an orchestrator capable of persisting the goal
and scheduling a continuation. The current MVP must name and verify its
supported runtime path. On a runtime without that capability, the adapter must
report an orchestration-capability defect to platform operations and must not
misreport `BLOCKED`, `DENY`, portability, or a need for user network
intervention.

The MVP supports coordinator-observed Codex/native child-agent retry while the
parent goal remains active, plus Trellis channel worker resume/respawn where
the coordinator remains alive. Recovery of a disconnected main conversation
is explicitly host/orchestrator-owned; repository Markdown cannot restart a
closed host stream and must not claim otherwise.

Persist the same `goal_id`, goal, scope, acceptance criteria, action digest,
approval intent, delivery identity, idempotency key, and evidence. Append only
attempt metadata, provider request ID, redacted error, backoff basis, and
`resume_at`. A transient approval transport failure produces no `ALLOW/DENY`.

Read operations may be replayed. Mutations reuse an idempotency key. If the
response was lost, query authoritative current state before replay. Without an
idempotency or state-read mechanism, stop the mutation and diagnose the
orchestration defect; do not blindly duplicate the side effect.

Reclassification requires independent evidence that waiting cannot change the
outcome. Only a resulting need for user-owned intent, authority, credentials,
deadline choice, or irreversible risk selection may be escalated to the user.
Scheduler failure is a platform-operations concern, not a user-network blocker.

## Evidence gates and recovery

A material gate is falsifiable: remove one required authoritative fact and its
verdict must change from `CONTINUE` to `BLOCK`, naming the missing fact.
Important delivery gates bind evidence to an exact delivery identity rather
than a branch name or narrative description.

After an irreversible transition, recovery may proceed without a new user
decision only if it is an equivalent, already-authorized state transition and
independent evidence proves the goal, delivery identity, preconditions, and
artifacts are unchanged. Recovery must not rewrite immutable history or weaken
acceptance. The v0.2.0 `gh release edit` repository-context repair is the worked
example: explicit repository targeting was equivalent after tag, commit, and
assets were independently verified.

## Completion model

Completion is a claim requiring one row per original requirement and explicit
constraint. Each row identifies the authoritative source, current evidence,
delivery identity, status (`PROVEN`, `CONTRADICTED`, `INCOMPLETE`, or
`MISSING`), and auditor rationale. Only all-`PROVEN` yields `CONTINUE`.

Intent, memory, partial green checks, manifests that do not cover the claim,
and plausible narratives are not proof.

## Validation strategy

Validation is lightweight and local:

1. A committed lightweight validator proves that normative rule definitions
   occur only in the governance contract, all adapters/cards point to it, and
   required surfaces and scenarios remain present.
2. Scenario review covers simple edit, ambiguous architecture, transient
   provider failure, deterministic CI failure, pre-delivery irreversible gate,
   and post-verification equivalent recovery.
3. Each governed scenario removes one required evidence item and must change
   `CONTINUE` to `BLOCK`.
4. The retry scenarios from Chatroom round 2 verify `WAIT_RETRY`, no user
   escalation, and safe mutation replay.
5. Goal-mode dispatch scenarios prove that retries preserve goal identity and
   that the bounded expert exits while the path reviewer persists.
6. The persistent reviewer and completion auditor remain independent and
   read-only.

No local Cargo, Docker, ffmpeg, or full-project compilation is required. This
task changes governance documents and light static/scenario artifacts only.
Temporary files, if any, live under `./tmp`.

## Rollout and rollback

Roll out as a local project customization in one commit boundary after a clean
planning/implementation/check sequence. Do not bundle unrelated Trellis
bootstrap files. A rollback removes the new project-local contract, skill,
roles, templates, and the workflow references together. It must not edit
template hashes or touch the separate `00-bootstrap-guidelines` task.

Upstream Trellis generalization is deferred until multiple projects provide
evidence that the activation and role model generalize without importing
StreamPrism-specific assumptions.
