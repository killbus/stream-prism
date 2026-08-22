# First-principles delivery governance SOP

## Goal

Turn the delivery discipline exercised during the v0.2.0 capability release
into a reusable, executable governance system for long-running agent work. The
system must keep implementation aligned with the user's actual outcome from
problem framing through irreversible release actions, while making uncertainty,
authority, evidence, and recovery decisions explicit.

The deliverable is not a narrative retrospective or a release-specific command
list. It is a reusable SOP plus the minimum supporting Agent/Trellis contracts
needed to make the SOP observable and enforceable.

## Background and evidence status

- The user and archived task records identify first-principles rejection of
  `muxed`/`hls_vod`, compatibility-by-default, and a proposed TLS-backend
  migration as decisive path corrections. The repository independently proves
  the resulting native-TLS/OpenSSL state; the original reviewer dialogue is
  retained only as session/task testimony.
- Archived planning and journal records describe exact-SHA gates, immutable
  release-candidate refs, fast-forward main, an annotated tag, draft-first
  publication, and an equivalent repository-context recovery. These are worked
  provenance, not a substitute for a fresh remote-state audit.
- Current repository evidence proves Trellis's base workflow is managed and
  hash-tracked, `.trellis/spec/**` is project-owned, existing check roles can
  self-fix, and no independent path reviewer, completion auditor, governance
  instance, or automatic provider-retry scheduler currently exists.
- The user requires disconnects, `429`, and retryable `5xx` failures to resume
  automatically without turning provider rejection into a request for user
  intervention. Deterministic failures still require diagnosis.
- A successful subset of checks is not completion evidence. Completion must map
  every requirement to authoritative evidence of matching scope and identity.

## Requirements

### R1: First-principles goal contract

- Start from the observable user outcome, fundamental facts, invariants, and
  explicit non-goals; do not derive the problem from existing schemas,
  dependencies, endpoints, or implementation names.
- Every proposed abstraction or compatibility mechanism must identify the fact
  that requires it. Convention, possible future use, and existing debt are not
  sufficient justification.
- Maintain a distinction between fact, assumption, open decision, selected
  decision, and evidence.

### R2: Boundary and authority ledger

- Record the relevant product, domain/Core, implementation/plugin, deployment,
  transport, build/CI, release, and downstream-validation boundaries.
- For each boundary, identify its owner, permitted decisions, forbidden
  inferences, inputs, outputs, and authoritative evidence.
- Prevent an incident in one boundary from silently authorizing a semantic
  change in another boundary.

### R3: Role-separated agent governance

- Define distinct contracts for the main coordinator, goal-driven Chatroom
  experts, implementation agent, quality-check agent, persistent path reviewer,
  and final completion auditor.
- Dispatch governed agents with an explicit bounded goal and preserve the same
  goal identity across transient retry. The decision expert exits on
  convergence; the task-wide path reviewer is resumed at material transitions.
- Chatroom experts resolve material uncertainty through competing theoretical
  or operational lenses. They do not implement and do not remain active after
  their decision scope has converged.
- The persistent path reviewer is read-only, independent of implementation,
  and follows the task across every applicable material boundary, including
  planning, implementation, commit, candidate, main, tag, publication, and
  recovery when those boundaries exist.
- Reviewers return evidence-backed `CONTINUE` or `BLOCK`; silence, absence of a
  finding, or generic approval is not a verdict.

### R4: Decision and escalation protocol

- Classify questions as repository-answerable facts, user-owned decisions, or
  unresolved expert judgments before asking the user.
- Route only material unresolved judgments to Chatroom review. Require multiple
  pressure-test rounds, explicit disagreement, rejected alternatives, and a
  durable convergence record.
- Escalate to the user only when authority or intent is genuinely missing;
  temporary network/provider failures must not be converted into user blockers.

### R5: Evidence-gated state machine

- Define named phases and irreversible transitions with required inputs,
  allowed actions, stop conditions, rollback/recovery rules, and evidence.
- Separate planning approval, implementation authorization, implementation
  correctness, path-alignment approval, and completion approval.
- Require exact artifact/revision identity at delivery boundaries; a narrower
  check cannot prove a broader requirement.
- Completion uses a requirement-to-evidence matrix and treats missing,
  indirect, stale, or merely consistent evidence as incomplete.

### R6: Failure classification and recovery

- Distinguish transient transport/provider failures from deterministic code,
  contract, permissions, environment, and workflow defects.
- Retry disconnects, 429, and explicitly selected 5xx failures automatically
  with bounded backoff; preserve the same goal and evidence standard.
- Exhausting one bounded attempt window enters a persisted
  `WAIT_RETRY(resume_at)` state and schedules another window; it is neither a
  task `BLOCKED` state nor an approval denial and must not trigger a request for
  user intervention. Repetition alone never reclassifies a transient failure
  as deterministic.
- State which runtime adapters can persist and resume a goal automatically.
  Lack of that orchestration capability is a platform defect and must not be
  reported as a user blocker or as successful portable enforcement.
- Retry side effects only with a stable idempotency identity, or read the
  authoritative external state before deciding whether to replay an action
  whose response was lost.
- Diagnose deterministic failures before changing code or architecture.
- After an irreversible transition, recovery may perform only an equivalent
  already-authorized state change whose preconditions are independently proven;
  it may not rewrite immutable history or weaken acceptance.

### R7: Durable and reusable artifacts

- Produce an SOP that is short enough to execute but links to precise role,
  boundary, decision, evidence, and failure contracts.
- Provide templates for a goal card, boundary ledger, decision record,
  `CONTINUE/BLOCK` gate report, failure classification, and completion matrix.
- Integrate with existing Trellis planning/execute/finish phases without
  duplicating their mechanics or turning every small task into a multi-agent
  ceremony.
- Preserve concrete anti-patterns from the release as tests/examples, including
  ontology leakage, compatibility-by-default, infrastructure-to-product scope
  drift, self-review, partial-green completion claims, and blind retry of a
  deterministic failure.
- Deliver the first version as a project-local but portable MVP. It may use
  Trellis integration points, but it must not assume that this project's
  governance choices are already suitable as upstream Trellis defaults.

## Acceptance Criteria

- [ ] AC1: A reader can determine when first-principles decomposition is
  mandatory and can trace every added mechanism to a stated fact or invariant.
- [ ] AC2: The boundary ledger makes the TLS/build incident classifiable as a
  build/transport concern that cannot authorize a product semantic migration.
- [ ] AC3: Chatroom convergence, implementation checking, persistent path
  review, and final completion audit have non-overlapping role contracts,
  triggers, inputs, outputs, termination conditions, and explicit goal-mode
  dispatch semantics.
- [ ] AC4: The SOP specifies every phase transition and requires an explicit,
  evidence-backed `CONTINUE/BLOCK` verdict at material irreversible boundaries.
- [ ] AC5: A failure matrix causes transient disconnect/429/selected-5xx events
  to retry automatically across bounded attempt windows, persists
  `WAIT_RETRY(resume_at)` without asking the user to intervene, protects
  side effects from duplicate replay, and routes independently proven
  deterministic failures to diagnosis.
- [ ] AC6: The completion matrix prevents a green subset, intent, memory, or a
  plausible narrative from being accepted as proof of the full outcome.
- [ ] AC7: A worked example reconstructs the v0.2.0 path, including the rejected
  TLS migration and the repository-context publication recovery, without making
  the SOP specific to StreamPrism releases.
- [ ] AC8: The mechanism has a proportionality rule: lightweight/reversible
  tasks avoid unnecessary Chatroom and persistent-review overhead, while
  material ambiguity, cross-boundary inference, continuity-risking multi-agent
  work, external side effects, or irreversible transitions trigger only the
  needed governance roles and gates.
- [ ] AC9: The durable source of truth and integration points are explicit;
  overlapping Trellis docs, skills, agent cards, and templates do not drift into
  competing definitions.
- [ ] AC10: Static checks or scenario tests demonstrate correct routing for at
  least: simple edit, ambiguous architecture, transient provider failure,
  deterministic CI failure, pre-tag release gate, and post-verification recovery.

## Out of Scope

- Replacing Trellis task planning, implementation, checking, or finish phases.
- A general-purpose autonomous-agent orchestration platform or user-authored
  workflow language.
- Product-domain architecture rules specific to StreamPrism media processing.
- Treating every task as requiring a Chatroom or persistent reviewer.
- Weakening user approval requirements for product intent or irreversible
  external actions.
- Publishing or generalizing this MVP as an upstream Trellis contribution;
  upstream adoption requires separate evidence across projects and a separate
  decision.

## Selected Scope Decision

- Build a project-local, portable MVP first and defer upstream/general Trellis
  scope.
- Keep `.trellis/workflow.md` authoritative for the base Trellis lifecycle and
  add only a governance activation/reference hook there.
- Put the sole normative governance overlay in
  `.trellis/spec/guides/delivery-governance.md`. Skills and role cards are thin
  adapters; templates and task files contain instance evidence only.
