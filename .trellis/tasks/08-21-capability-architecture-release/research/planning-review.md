# Goal-driven planning review

Three independent agents reviewed the converged PRD/design/implementation plan
in read-only Goal mode: architecture, operations/release, and skeptic. All three
initially returned NO START. Their overlapping blockers were treated as
structural evidence and incorporated before task activation.

## Incorporated corrections

- Replaced `video|audio|muxed` track roles with representations containing typed
  audio/video streams.
- Added three-state source capabilities, provenance evidence, positive
  requirements, and explicit unknown/non-entailment rules for Direct.
- Moved capability definitions and conformance records to a trusted local
  direction; deployment bindings invoke but cannot invent guarantees, and
  handshake only compares runtime identity.
- Made internal leases non-serializable and introduced selected-audience lease
  materialization for RPC with origin/header/effect/expiry restrictions.
- Made idempotency request-local and bound it to generation, contract, revision,
  asset/auth/requirements, and canonical body digest.
- Closed the production path: strict YouTube split resolution, HLS RPC accepts
  supported one- or multi-representation assets, and a hard real-media
  pre-release conformance harness replaces the former waiver.
- Removed ungrounded tenant/capability quota layers. v0.2 uses an atomic global
  plus implementation coordinator with no queued permit holding.
- Assigned retry/circuit only to the service; transports perform one attempt.
- Froze bounds, circuit/quarantine behavior, metrics surface/labels, safe
  readiness, public problem mapping, and release draft/preflight requirements.
- Expanded five overloaded commits into seven reviewable boundaries.
- Froze nine named metrics with behavioral scrape assertions, made conformance
  evidence two-stage to avoid self-trust, and inserted immutable candidate refs
  before main so GitHub-only failures do not require rewriting published history.
- Corrected hosting proof to use one capability definition with separate
  artifact-bound descriptors/records, and froze canonical guarantee shape,
  exhaustive RPC error status/code classification, and request-size bounds.

## Commit-boundary ruling

The prior five-commit shape placed scheduler, config, secrets, readiness, API,
legacy deletion, and integration tests in one C4. That was not independently
reviewable or revertible. Seven boundaries are now authoritative:

1. RFC/schemas/planning evidence
2. domain/ports/trusted registry
3. Resolver/Direct/Render
4. single-attempt RPC v2
5. operational substrate
6. API cutover/legacy deletion
7. release/version/workflows/docs

Fixups remain attached to these owners and are autosquashed before first push.
