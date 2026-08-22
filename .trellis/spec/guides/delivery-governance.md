# Delivery Governance Contract

> **Authority**: This file is the sole normative source for StreamPrism's
> project-local delivery-governance overlay. `.trellis/workflow.md` continues
> to own the base Trellis Plan/Execute/Finish lifecycle. Skills, role cards,
> templates, task records, and tests cite this contract; they do not redefine
> it.

The overlay protects the user's outcome across ambiguity, boundary crossings,
long-running handoffs, external side effects, irreversible transitions, and
recovery. It adds evidence and independent gates without adding Trellis task
statuses or replacing ordinary implementation and quality checks.

## GOV-01: Activate proportionally

Use the basic Trellis path when work is local, reversible,
repository-answerable, and has no material cross-boundary ambiguity. A routine
implement/check handoff and an ordinary reversible repository commit do not
activate this overlay by themselves.

Activate governance when at least one observable trigger exists:

- the user outcome or ontology is materially ambiguous;
- a decision or claimed proof crosses product, domain/Core, plugin,
  deployment, transport, build/CI, delivery, or downstream-validation
  boundaries;
- enough independent handoffs make goal or evidence continuity a material
  risk;
- an action causes an external side effect, changes an immutable identity, or
  is otherwise difficult to reverse;
- recovery follows an irreversible transition; or
- evidence from one boundary is offered as authority for another.

Activate only the mechanisms demanded by the trigger. Unresolved material
judgment requires bounded expert convergence. Long-running, cross-boundary, or
irreversible paths require persistent path review. Simple edits require
neither.

## GOV-02: Anchor the goal in facts

Record one stable `goal_id`, the observable user outcome, acceptance criteria,
fundamental facts, invariants, assumptions, open decisions, selected decisions,
and explicit non-goals. Do not derive the problem from existing schemas,
dependencies, endpoints, implementation names, or current debt.

Every proposed abstraction, compatibility layer, or mechanism must cite the
fact or invariant that requires it. Convention, possible future use, and
existing debt are not sufficient. Preserve the distinction between fact,
assumption, decision, and evidence throughout the task.

## GOV-03: Bound authority and inference

Assess at least product, domain/Core, implementation/plugin, deployment,
transport, build/CI, release, and downstream-validation boundaries; mark a
category not applicable rather than silently omitting it. For every relevant
boundary, record its owner, user-owned authority, facts and invariants,
permitted decisions, forbidden inferences, inputs, outputs, authoritative
evidence, reversibility, and recovery conditions. A failure or fact authorizes
action only inside its owning boundary unless independent evidence proves a
causal requirement across another boundary.

An ARM/OpenSSL build failure, for example, may authorize a build-image or
dependency correction. It does not authorize replacing the product's HTTP TLS
backend without separate product-boundary evidence.

## GOV-04: Route questions by decision ownership

Before asking the user, classify a question as:

1. a repository-answerable fact, which the coordinator researches;
2. a user-owned decision about outcome, authority, credentials, deadline, or
   irreversible risk, which the coordinator escalates with evidence; or
3. an unresolved expert judgment, which the coordinator sends to bounded
   expert review only when material.

Temporary provider or transport failure is not missing user intent. Neither an
expert nor a reviewer may manufacture user authority or redefine the goal.

## GOV-05: Bound Chatroom convergence

Use existing Chatroom or native-worker mechanisms under an explicit,
short-lived decision goal. The dispatch carries the active task, `goal_id`,
bounded question, acceptance conditions, authority, and termination condition.
Require competing lenses, multiple pressure-test rounds where material,
explicit disagreement, falsifiers, rejected alternatives, the decision owner,
and a durable convergence record.

Expert agreement is advisory evidence, not user authority. Experts do not
implement. The bounded goal ends when its decision scope converges; it must not
silently inherit another tool's persistent-until-user-exits lifecycle or remain
active as standing supervision.

## GOV-06: Separate roles and preserve goal identity

The coordinator owns routing, records, and user communication. The implementer
changes the authorized scope. The quality checker may find and mechanically
fix correctness defects. The persistent path reviewer is independent and
strictly read-only, and returns only evidence-backed `CONTINUE` or `BLOCK` on
goal/path alignment at applicable material transitions. The final completion
auditor is fresh, read-only, and evaluates the full requirement-to-evidence
matrix; it does not repair the work.

No role substitutes for another. In particular, a write-capable quality check,
silence, an empty finding list, or generic approval is not path review.

Every governed dispatch uses explicit runtime goal mode when available and
carries the active task, `goal_id`, bounded objective, acceptance, authority,
and termination. Resume the same task-wide reviewer goal at later gates. A
transiently interrupted agent resumes the same goal rather than a narrower
convenience goal. If the runtime has no native goal identity, the task-local
goal record is the portable identity and must round-trip unchanged.

| Role | Trigger and bounded authority | Required output | Termination |
| --- | --- | --- | --- |
| Coordinator | Governed task; route work, preserve records, communicate with the user, but never invent user intent | Current goal, ledgers, decision/gate requests, evidence map | Handoff or task completion |
| Bounded expert | Material expert judgment remains unresolved after research; advise without implementing | Thesis, disagreement, falsifier, recommendation, convergence record | Decision scope converges |
| Implementer | Reviewed plan and implementation authority exist; change only the authorized scope | Changes and scoped verification evidence | Implementation handoff |
| Quality checker | Changed scope needs correctness review; may self-fix mechanical defects | Findings, fixes, checks, residual risks | Quality handoff |
| Persistent path reviewer | A governed path reaches an applicable material planning, implementation, commit, candidate, main, tag, publication, or recovery boundary; read-only and may block | Evidence-backed path `CONTINUE` or `BLOCK` | Task completion or explicit abandonment |
| Completion auditor | The full task claims completion; fresh and read-only | Requirement-to-current-evidence matrix and one final verdict | Final verdict |

## GOV-07: Gate material state transitions

The governance overlay records these phases alongside, without replacing, the
base Trellis lifecycle:

```text
FRAME -> DECIDE -> AUTHORIZE -> EXECUTE -> VERIFY -> DELIVER -> COMPLETE
             |                    |          |
             +-- DIAGNOSE <-------+----------+
                         |
                         +-- WAIT_RETRY(resume_at) -- automatic resume --> prior phase
```

Each material transition records the unchanged goal and acceptance identity,
current delivery identity when one exists, authoritative inputs and evidence,
responsible role and bounded authority, an explicit `CONTINUE` or `BLOCK`, and
the next or recovery action. Planning approval, implementation authorization,
implementation correctness, path alignment, and completion approval are
distinct claims.

Before a difficult-to-reverse or irreversible transition, the persistent path
reviewer must evaluate the exact proposed transition and delivery identity.
`BLOCK` stops that transition but does not redefine the task goal.

| Transition | Required inputs | Allowed action | Stop condition | Return/recovery | Required evidence |
| --- | --- | --- | --- | --- | --- |
| `FRAME -> DECIDE` | Goal, acceptance, facts, invariants, non-goals, activation result, boundary ledger | Research facts and route open questions by authority | Goal, authority, or a material boundary is unresolved | Return to `FRAME` and obtain the missing owner/fact | Goal record and boundary ledger |
| `DECIDE -> AUTHORIZE` | Repository facts, user-owned decisions, and any required bounded convergence | Select a supported path and request the required authorization | Material judgment has not converged or user-owned intent is absent | Resume the bounded decision or ask the decision owner | Decision/convergence record with rejected alternatives |
| `AUTHORIZE -> EXECUTE` | Reviewed plan, explicit implementation authority, unchanged `goal_id`, and applicable path verdict | Change only the authorized scope | Authorization is absent/stale, identity changed, or the path verdict is `BLOCK` | Return to `DECIDE`/`AUTHORIZE` | Authorization identity and gate report |
| `EXECUTE -> VERIFY` | Exact implementation/diff identity and implementer handoff | Run scoped and full-scope quality checks | Scope drift, missing handoff evidence, or deterministic failure | Enter `DIAGNOSE` or return to authorization | Diff identity, checks, and findings |
| `VERIFY -> DELIVER` | Full-claim verification, exact delivery identity, user authority for the side effect, and applicable path verdict | Perform only the reviewed delivery transition | Evidence is missing/stale/narrower, identity differs, or verdict is `BLOCK` | Correct and reverify; do not perform the transition | Verification, authorization, and path gate report |
| `DELIVER -> COMPLETE` | Authoritative delivered-state read and the full requirement matrix | Run the fresh completion audit and record the result | Any row is not proven or delivery state/identity is uncertain | Enter equivalent recovery or return to the owning earlier phase | External-state evidence and completion report |
| `* -> DIAGNOSE` | Deterministic evidence or an unknown requiring investigation | Investigate the owning boundary without widening scope | Cause/authority is unproven or a cross-boundary inference is proposed | Return to the prior phase only after correction and re-verification | Failure classification and causal evidence |
| `* -> WAIT_RETRY(resume_at)` | Transient evidence, preserved goal/action identity, safe replay basis, and capable scheduler | Persist the retry journal and schedule the same goal | Replay is unsafe or scheduling capability is absent | Diagnose the orchestration defect; otherwise resume the prior phase | Attempt window, backoff basis, `resume_at`, and scheduler evidence |

## GOV-08: Make evidence gates falsifiable

Gate evidence must be current, authoritative, sufficient for the full claim,
and bound to the exact artifact/revision/delivery identity where one exists. A
narrower check, indirect evidence, stale result, memory, intent, or plausible
narrative cannot prove a broader claim.

A material gate is valid only if removing one required authoritative item
changes `CONTINUE` to `BLOCK` and the report names the missing or rejected
claim. Record the evidence cursor or source identity so later review cannot
silently substitute a different revision.

## GOV-09: Continue transient failures automatically

Classify disconnects, `429`, configured retryable `5xx`, and `403` responses
with explicit rate-limit evidence as `TRANSIENT`. Bound attempts and elapsed
time within each attempt window, honor `Retry-After`, otherwise use exponential
backoff with jitter, and impose a minimum cooldown and maximum probe rate.

Exhausting a window persists `WAIT_RETRY(resume_at)` in task governance
evidence and schedules a new window automatically. It is not a Trellis task
status, `BLOCKED`, `DENY`, failure, or a request for user intervention. A
per-window budget prevents a hot loop; it is not a lifetime limit on the goal.
Repetition alone never makes a transient condition deterministic. A transient
approval transport failure records no `ALLOW` or `DENY`.

Preserve `goal_id`, goal, scope, acceptance criteria, action digest, approval
intent, delivery identity, idempotency key, and prior evidence. Append only
attempt/window metadata, time, provider request ID, redacted error, backoff
basis, `resume_at`, and the evidence cursor.

| Observed evidence | Classification | Route | User/approval effect |
| --- | --- | --- | --- |
| Stream disconnect | `TRANSIENT` | Retry in the current bounded window | None |
| `429` with or without `Retry-After` | `TRANSIENT` | Honor `Retry-After`; otherwise exponential backoff with jitter | None |
| Configured retryable `5xx` | `TRANSIENT` | Retry; on window exhaustion persist and schedule `WAIT_RETRY(resume_at)` | None |
| `403` with explicit rate-limit evidence | `TRANSIENT` | Apply the rate-limit retry route | None |
| Ordinary permission `403` | `DETERMINISTIC` | Permission diagnosis | Escalate only if user-owned authority or credentials are proven necessary |
| Reproducible code, contract, input, build, environment, or workflow failure | `DETERMINISTIC` | Diagnose the owning boundary | No provider-retry escalation |
| Insufficient classification evidence | `UNKNOWN` | Investigate and preserve scope | No speculative user or architecture escalation |

## GOV-10: Resume only through a safe runtime and replay path

The supported MVP adapters are coordinator-observed Codex/native child retry
while the parent goal remains active and Trellis channel worker resume/respawn
while the coordinator remains alive. The coordinator must persist the same goal
and schedule the continuation. Restarting a disconnected main host conversation
is host/orchestrator-owned and is not guaranteed by repository policy.

A runtime unable to persist or schedule the same goal has an
orchestration-capability defect routed to platform operations. Do not report it
as `BLOCKED`, `DENY`, successful portability, or a need for the user to repair
provider infrastructure.

Read-only operations may be replayed. Mutations reuse one stable idempotency
key. If a response is lost, read authoritative external state using that
identity before deciding whether replay is needed. Without idempotency or a
state-read mechanism, stop the mutation and diagnose the orchestration defect;
never blindly duplicate the side effect.

## GOV-11: Diagnose deterministic and unknown failures

Classify reproducible code, contract, input, build, environment, workflow, and
ordinary permission failures, plus independently proven permanent external
state, as `DETERMINISTIC`. Stop transport retry, identify the owning boundary,
and diagnose before changing code or architecture. A successfully transported
non-retryable contract response, revoked permission, local validation failure,
or permanent removal may independently justify reclassification.

Classify insufficient evidence as `UNKNOWN`; investigate without speculative
architecture changes or asking the user to repair provider infrastructure.
Escalate only when independent deterministic evidence proves progress needs
user-owned intent, authority, credentials, deadline choice, or irreversible
risk selection.

## GOV-12: Constrain post-transition recovery

After an irreversible transition, continue without a new user decision only
for an equivalent, already-authorized state transition. Independent evidence
must prove that the goal, exact delivery identity, preconditions, artifacts,
and approval intent are unchanged. Recovery may not rewrite immutable history,
change semantics, widen scope, or weaken acceptance; otherwise return to the
appropriate decision or authorization gate and `BLOCK` the proposed recovery.

## GOV-13: Prove completion requirement by requirement

The completion auditor records one row for every original requirement,
acceptance criterion, and explicit constraint. Each row names its authoritative
source, current evidence, delivery identity where applicable, status
(`PROVEN`, `CONTRADICTED`, `INCOMPLETE`, or `MISSING`), and rationale. Only an
all-`PROVEN` matrix permits `CONTINUE` to `COMPLETE`.

A green subset, intent, memory, unchecked manifest, or consistent narrative is
not completion proof. The completion auditor cannot create missing evidence or
substitute for quality checking and path review.

## GOV-14: Capture learning without creating policy drift

After verification, preserve reusable boundary contracts, failure distinctions,
and prevention mechanisms through the normal Trellis spec-update step. Keep
task-specific decisions and observed evidence in task records. Any reusable
governance rule change is made here first; adapters, role cards, templates, and
fixtures may cite stable IDs but must not define alternate policy.

## Explicit non-goals

- No general orchestration engine or user-authored workflow DSL.
- No mandatory Chatroom or persistent reviewer for every task.
- No compatibility mechanism without a stated fact or invariant requiring it.
- No new Trellis status for `WAIT_RETRY`.
- No claim that repository prose can restart a disconnected main host session.
- No automatic upstream Trellis generalization; that requires separate
  multi-project evidence and approval.
