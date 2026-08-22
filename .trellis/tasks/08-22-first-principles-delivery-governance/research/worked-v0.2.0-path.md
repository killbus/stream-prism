# Worked example: reconstructed v0.2.0 delivery path

Date: 2026-08-22
Goal ID: `worked-v0.2.0-capability-release`
Canonical contract: `.trellis/spec/guides/delivery-governance.md`
Rule references: GOV-02, GOV-03, GOV-05, GOV-07, GOV-08, GOV-11, GOV-12,
GOV-13

## Evidence boundary

This is a retrospective reconstruction, not a fresh audit of GitHub or the
historical conversation.

### Repository-recorded evidence

- The archived task is marked completed and records pre-C1 SHA
  `4a3efd017e94730e6f6221067c152b20860d9c62`, seven logical commit boundaries,
  and release-candidate prefix `release-candidate/v0.2.0-` in
  `task.json`.
- The archived PRD and implementation plan require immutable candidate refs,
  exact-SHA CI/Docker/preflight evidence, fast-forward main, an annotated tag,
  draft-first publication, five archives and checksums, and no retagging.
- `research/planning-review.md` records that three independent read-only goal
  reviewers initially returned `NO START`, after which the task corrected
  ontology, authority, conformance, retry, and commit boundaries.
- `research/chatroom-decisions.md` records the converged and rejected
  alternatives, including typed representations instead of `muxed`,
  `hls_vod` as a guarantee rather than an implementation/profile name, no
  compatibility route that preserved old semantics, and no generic workflow
  DSL.
- `.trellis/spec/backend/quality-guidelines.md` now records that a no-checkout
  mutating `gh` command requires explicit repository identity and that its
  absence is a deterministic workflow defect.

### Retrospective process testimony

- `.trellis/workspace/killbus/journal-1.md` says v0.2.0 shipped from immutable
  RC5 after exact-SHA gates, kept reqwest native-tls/OpenSSL, reverted unrelated
  Rustls drift, and recovered a verified draft publication by correcting
  repository context.
- The original persistent reviewer transcript and phase-by-phase verdicts are
  not retained in this repository. The current governance task's PRD and
  research summarize those corrections, but that summary is testimony rather
  than an independently replayable historical review log.

### Not freshly proven here

The current remote tag, release visibility, workflow runs, asset set, and image
indexes were not queried for this reconstruction. The journal's delivery claims
must not be reused as fresh remote-state evidence.

## Reconstructed governance path

| Phase | Recorded path evidence | Governance reading |
| --- | --- | --- |
| FRAME | The outcome was a capability architecture and verified v0.2.0 delivery, not preservation of current provider/profile names. | Existing names did not define the goal (GOV-02). |
| DECIDE | Bounded expert rounds selected `Resolve -> Present -> Render`, separated capability/implementation/deployment authority, and recorded rejected alternatives. | Material ontology disagreement converged and terminated (GOV-05). |
| AUTHORIZE | Three independent reviewers initially returned `NO START`; corrections made requirements, evidence, and seven concern boundaries reviewable. | Silence or a green subset was not treated as authorization (GOV-07/GOV-08). |
| EXECUTE | Work was split into seven concern-owned commits and excluded unrelated bootstrap files. | Scope and rollback boundaries remained explicit (GOV-03). |
| VERIFY | The plan required exact-SHA CI, Docker, five-target preflight, and two-stage HLS conformance before irreversible delivery. | Evidence was bound to the candidate identity and full claim (GOV-08). |
| DELIVER | The plan required a unique immutable candidate, non-force fast-forward of main, annotated tag, verified draft assets, and publish as the final mutation. | Each irreversible step had a distinct identity and evidence gate (GOV-07). |
| RECOVER | The journal reports that the final no-checkout publication command lacked repository context after earlier verification. Explicit repository targeting completed the same draft-to-public transition. | Because tag, commit, assets, and prior authorization were reported unchanged, this was an equivalent recovery rather than a new release decision (GOV-12). |
| COMPLETE | The archived task and journal summarize the result, but this reconstruction does not claim that the historical completion matrix can be recreated from evidence not retained locally. | Missing historical evidence remains labeled rather than inferred (GOV-13). |

## Boundary correction: TLS

An ARM/OpenSSL build incident belonged first to the build/transport boundary.
The proposed Rustls migration crossed into product dependency and HTTP behavior
without independent product evidence. The path correction retained
native-tls/OpenSSL and fixed the owning build boundary. This example shows why
causal evidence from one boundary cannot authorize an unrelated semantic change
(GOV-03/GOV-11).

## Anti-patterns retained by this example

- ontology leakage: deriving domain semantics from `muxed`, `hls_vod`, or old
  provider/profile names;
- compatibility by default: retaining an old route or adapter without a fact
  requiring it;
- infrastructure-to-product drift: using a build failure to justify a product
  TLS-backend migration;
- self-review: treating implementation/check output as independent path
  approval;
- partial-green completion: treating one successful workflow or artifact set
  as proof of the release outcome;
- blind deterministic retry: rerunning a reproducible no-repository-context
  `gh` failure instead of correcting its workflow boundary.

This reconstruction is reusable because the governing facts are boundary,
authority, identity, evidence, and reversibility—not StreamPrism-specific
release commands.
