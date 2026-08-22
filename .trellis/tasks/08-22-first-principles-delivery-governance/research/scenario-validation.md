# Delivery governance scenario validation

Date: 2026-08-22
Goal ID: `first-principles-delivery-governance-v1`
Canonical contract: `.trellis/spec/guides/delivery-governance.md`

## Method and result

The structured JSON fixtures under `tests/governance/` were inspected against
their cited GOV rules. Each fixture retains the positive evidence set and a
negative mutation that removes one named member of that set. The committed
checker verifies topology and evidence-record completeness; it deliberately
does not reinterpret the contract as a second policy engine.

Executed command:

```text
python3 scripts/check_delivery_governance.py
```

Observed result after the initial fixture set:

```text
delivery governance validation: PASS (14 canonical rules, 12 scenarios, 2 negative self-tests)
```

The final verification run is recorded in the implementation handoff after all
task-local evidence changes.

The checker also runs two in-memory malformed-copy tests through the same
production helpers: one leaves the supposedly removed evidence in the negative
fixture, and one removes the completion matrix's `Evidence identity` column.
Both must be rejected before the checker can report `PASS`.

## Positive and negative exercises

| Scenario | Positive evidence and observed verdict | Removed evidence | Negative verdict and rejected claim |
| --- | --- | --- | --- |
| Simple reversible edit | Bounded diff, normal scoped check, and no activation trigger -> `CONTINUE` on the basic Trellis path | Normal scoped check | `BLOCK`: verification is missing; governance ceremony remains unnecessary |
| Ambiguous architecture/ontology | Goal facts, disagreement, pressure tests, rejected alternatives, and owner convergence -> `CONTINUE` to authorization | Rejected alternatives | `BLOCK`: convergence could be untested agreement |
| Disconnected child | Same `goal_id`, action digest, coordinator observation, and scheduled continuation -> `CONTINUE` to automatic retry | Stable goal identity | `BLOCK` the replay claim; failure remains transient and is not escalated |
| HTTP 429 | `Retry-After: 120`, same `goal_id`, and no earlier request -> `CONTINUE` to automatic retry in the current window | Stable goal identity | `BLOCK` the replay claim; absence of `Retry-After` would instead use the GOV-09 fallback |
| Retryable 503/window exhaustion | Allowlisted 503, bounded exhausted window, persisted `resume_at`, same `goal_id`, and next window scheduled -> `CONTINUE` to `WAIT_RETRY(resume_at)` | Persisted `resume_at` | `BLOCK` the durable scheduling claim; task remains `in_progress`, no approval verdict or user escalation |
| Rate-limit 403 | Explicit rate-limit evidence, same `goal_id`, and scheduled continuation -> `CONTINUE` to automatic retry in the current window | Explicit rate-limit evidence | `BLOCK` transient classification as `UNKNOWN`; do not treat it as permission denial without evidence |
| Deterministic CI/build failure | Same revision, reproducible error, owning boundary, and causal record -> `CONTINUE` to `DIAGNOSE` | Reproducible error | `BLOCK` deterministic classification; do not retry or change architecture speculatively |
| Irreversible pre-delivery gate | User authorization, independent verdict, exact revision, artifact digests, and full-scope verification -> `CONTINUE` | Exact revision identity | `BLOCK`: evidence cannot be tied to the proposed immutable delivery |
| Equivalent post-verification recovery | Unchanged goal, identity, artifacts, approval, and authoritative state read -> `CONTINUE` | Same artifact digests | `BLOCK`: equivalence is unproven |
| Side-effect response loss | Stable idempotency key, state read by that identity, action digest, and same `goal_id` -> `CONTINUE` to reconcile | Authoritative state read | `BLOCK` blind replay; keep the transport classification and do not ask the user |
| Unsupported scheduler | Capability inspection proves no scheduler and routes the defect to platform operations without a portability claim -> `CONTINUE` to diagnosis | Runtime capability inspection | `BLOCK` any claimed support; no user-network escalation |
| TLS boundary drift | Build diagnosis plus independent product requirement and product acceptance evidence -> `CONTINUE` to a product decision | Independent product TLS requirement | `BLOCK` product migration based only on ARM/OpenSSL build evidence |

## Retry and runtime invariants exercised

- The disconnect, 429, retryable-5xx, rate-limit-403, and response-loss fixtures
  carry explicit `goal_id`; every resumable positive case uses that same ID.
- Exhausted 503 windows retain Trellis task status `in_progress`, record
  `WAIT_RETRY(resume_at)`, schedule another window, emit no approval verdict,
  and do not request user intervention.
- The response-loss fixture requires both a stable idempotency identity and an
  authoritative state read before deciding whether replay is necessary.
- Supported adapter fixtures are limited to coordinator-observed Codex/native
  child retry and Trellis channel worker resume/respawn while the coordinator
  remains alive.
- The unsupported-scheduler fixture routes lack of scheduling to platform
  operations. No fixture claims that repository policy can restart a
  disconnected main host conversation.

## Role and lifecycle evidence

- The bounded Chatroom records terminate after convergence.
- The path-reviewer card retains one task-wide goal and is read-only.
- The completion-auditor card is fresh, read-only, and terminates after one
  final verdict.
- The workflow references the overlay without adding a `WAIT_RETRY` task
  status or replacing Plan/Execute/Finish.
