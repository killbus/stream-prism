# Chatroom round 2: transient retry lifecycle

Date: 2026-08-22

## Bounded goal

Decide what happens after one automatic retry window is exhausted without
turning temporary provider or transport failures into a user blocker, an
approval denial, or an infinite hot loop.

## Converged ruling

- Classify disconnects, `429`, configured retryable `5xx`, and `403` responses
  carrying explicit rate-limit evidence as transient. A normal permission
  `403` is deterministic evidence and is not included.
- Bound attempts and elapsed time inside one window. Honor `Retry-After` and
  otherwise use exponential backoff with jitter.
- Window exhaustion persists `WAIT_RETRY(resume_at)` and automatically opens a
  new window after cooldown. It is not `BLOCKED`, failure, or `DENY`.
- A retry budget limits work per window; it is not a lifetime limit on the
  user's goal. Minimum cooldown, maximum probe frequency, and a circuit-breaker
  probe prevent a hot loop.
- Preserve `goal_id`, goal, scope, acceptance criteria, action digest, approval
  intent, idempotency key, and prior evidence. Append only the attempt/window,
  time, state, provider request ID, redacted error, backoff basis, and
  `resume_at`.
- Read-only operations can be replayed. Side effects reuse one idempotency key.
  When a response is lost, read authoritative external state before replaying.
  An action with neither idempotency nor a state-read mechanism must not be
  blindly replayed; that is an orchestration-design defect, not a reason to ask
  the user to fix the network.
- Count and elapsed time alone never turn a transient error into a deterministic
  one. Reclassification requires independent evidence that waiting cannot
  change the result, such as a successfully transported non-retryable contract
  error, revoked permission, local input-validation failure, or permanent
  resource removal.
- User escalation is legitimate only when independent deterministic evidence
  proves that progress requires user-owned intent, authority, credentials, or
  an irreversible risk choice. A user-owned deadline choice may also be
  escalated. Scheduler failure belongs to platform operations. Attempt-window
  exhaustion alone is never a user blocker.

## Scenario oracles

1. Disconnect then success: retry with the same goal, action digest, and
   idempotency key; do not ask the user.
2. `429` plus `Retry-After: 120`: make no request before 120 seconds, then resume
   automatically.
3. Retryable `503` exhausts one window: persist `WAIT_RETRY` with `resume_at`,
   never `BLOCKED`.
4. Retryable `503` spans many windows: keep the transient classification and
   rate-limited probes; repetition is not deterministic evidence.
5. Rate-limit `403`: retry; permission `403`: enter permission diagnosis.
6. A `POST` response is lost: query by the same idempotency identity before any
   replay; never create a new identity.
7. The same source revision reproducibly fails compilation: skip transport
   retry and enter deterministic diagnosis.
8. A transient approval call fails: do not record `DENY`; retry the same
   approval intent after recovery.

## Termination

The decision scope converged. This Chatroom role is complete and must not stay
active merely to supervise later implementation.
