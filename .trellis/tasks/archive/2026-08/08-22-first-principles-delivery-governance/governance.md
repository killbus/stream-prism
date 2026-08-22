# Delivery Governance Evidence: First-principles delivery governance SOP

Canonical contract: `.trellis/spec/guides/delivery-governance.md`

## Goal Record

Rule references: GOV-01, GOV-02, GOV-06

- Goal ID: `first-principles-delivery-governance-v1`
- Observable outcome: a reusable, executable project-local governance overlay
  that keeps long-running agent delivery aligned with the user's outcome.
- Acceptance identity: PRD R1-R7 and AC1-AC10 in this task directory.
- Scope: canonical contract, minimal workflow reference, thin skill,
  two read-only role cards, evidence template, validator, fixtures, and
  task-local evidence.
- Fundamental facts: the workflow owns the base lifecycle; `.trellis/spec/**`
  is project-owned; existing quality check can self-fix; no independent path or
  completion role existed; repository prose cannot restart a closed host.
- Invariants: one normative overlay; stable goal identity; bounded authority;
  exact evidence identity; no user escalation for provider turbulence.
- Assumptions: coordinator-observed native-child and live-coordinator channel
  retries are the supported MVP runtime paths.
- Open decisions: none at implementation start.
- Selected decisions: project-local MVP; canonical guide; reference-only
  adapters; evidence-only template; topology/evidence checker.
- Explicit non-goals: product/TLS/release changes, general workflow DSL,
  upstream Trellis defaults, compatibility by default, universal host restart.
- Mechanism-to-fact links: recorded in PRD, design, and
  `research/current-governance-surfaces.md`.
- Governance activation evidence: cross-boundary, long-running multi-agent
  continuity, retry, and irreversible-delivery requirements triggered GOV-01.

## Boundary and Authority Ledger

Rule reference: GOV-03

| Boundary | Owner | User-owned authority | Facts/invariants | Permitted decisions | Forbidden inferences | Inputs | Outputs | Authoritative evidence | Reversibility/recovery |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Product | Product owner; out of scope here | Any product-semantic change | No product behavior was requested | N/A in this task | Governance work authorizes product behavior changes | N/A | No product changes | PRD scope guard and changed-file review | Exclude or revert any product change |
| Domain/Core | Domain owner; out of scope here | Any domain ontology change | Governance models evidence, not media semantics | N/A in this task | Existing Core names define the governance goal | N/A | No Core changes | PRD and canonical GOV-02 | Exclude or revert any Core change |
| Implementation/plugin | Product implementers; out of scope here | Any runtime implementation change | Only governance adapters are authorized | Add the project-local governance skill | A local skill is product/plugin implementation | Canonical GOV rules | Thin pointer/execution adapter | Skill diff and topology validator | Remove adapter with overlay rollback |
| Deployment | Operations; out of scope here | Any deployment mutation | No deployment action is authorized | N/A in this task | Governance docs authorize deployment | N/A | No deployment changes | PRD scope guard | Exclude or revert any deployment change |
| Transport | Live coordinator/runtime | No new user decision for provider turbulence | Goal identity survives transient child retries | Resume supported same-goal child/channel work | Claiming repository policy restarts a lost main host | Retry observation and preserved goal record | Retry journal or capability defect | Runtime notices and retry fixtures | Resume safely or route scheduler defect to platform operations |
| Build/CI | Repository verifier | Any expansion to heavyweight validation | Only planned lightweight checks are allowed | Run prescribed Python/search/diff checks | A build incident authorizes product/TLS drift | Current governance files | Scoped verification results | Command output and TLS fixture | Diagnose deterministic failure in this boundary |
| Release | User/release owner; out of scope here | Any tag, publication, or release mutation | This task changes no release state | N/A in this task | The worked example authorizes a new release action | Historical records only | No release mutation | Scope guard and git-status review | Exclude changes; never rewrite release history |
| Downstream validation | Quality checker and completion auditor | Acceptance remains user-owned | A narrower green check cannot prove the full outcome | Validate topology/evidence, then audit every requirement | Validator success substitutes for path/completion verdicts | Fixtures, exact task evidence, required commands | Check results and completion report | Validator output, gate reports, and completion matrix | Correct evidence gaps and rerun before completion |
| Trellis lifecycle | `.trellis/workflow.md` | Task creation/start/finish intent | Base statuses and phases remain unchanged | Add minimal overlay references | Adding `WAIT_RETRY` as task status | Canonical path and stable GOV IDs | Phase and breadcrumb pointers | Workflow text and task status | Revert references with overlay surfaces |
| Governance policy | Canonical guide | Goal and irreversible authorization | One project-owned normative source | Define project-local GOV rules | Policy copied into adapters/templates | Reviewed PRD/design/research | Canonical GOV-01 through GOV-14 | Rule-heading and reference checks | Revert overlay as one boundary |
| Agent execution | Coordinator and bounded roles | User goal remains fixed | Roles have non-substitutable authority | Implement, check, review, and audit within role | Self-review or manufactured authority | Active task, goal, acceptance, evidence | Changes, checks, gate reports, audit | Role cards, dispatch goal, reports | Resume same goal after transient interruption |

## Decision and Chatroom Convergence Record

Rule references: GOV-04, GOV-05

- Decision ID: `authority-and-retry-layout`
- Goal ID: `first-principles-delivery-governance-v1`
- Bounded question: where policy lives, how roles divide authority, and how
  transient retry continues without user escalation.
- Repository-answerable facts: ownership/update boundaries and runtime
  capabilities in `research/current-governance-surfaces.md`.
- User-owned decisions: project-local MVP and implementation approval.
- Unresolved expert judgment: canonical placement, role separation, retry
  exhaustion, and safe replay.
- Lenses and theses: Simon, Popper, Ostrom, and Deming in Chatroom round 1;
  bounded retry discussion in round 2.
- Pressure-test rounds: two retained rounds plus independent planning review.
- Explicit disagreements: whether workflow or a project-local guide should own
  the overlay; how retry-window exhaustion terminates.
- Falsifiers: duplicate policy, non-independent gate, missing evidence that
  leaves `CONTINUE` unchanged, or transient exhaustion reported as denial.
- Selected alternative: project-owned canonical guide with thin adapters and
  persistent `WAIT_RETRY(resume_at)` evidence.
- Rejected alternatives and reasons: full policy in managed workflow, policy
  in skills/cards, a general DSL, mandatory Chatroom, and lifetime retry limit.
- Decision owner: user for scope; coordinator for implementation routing.
- Convergence evidence: `research/chatroom-round-1.md` and
  `research/chatroom-round-2-retry-lifecycle.md`.
- Termination evidence: each research record explicitly closes its bounded
  decision scope.

## Material Gate Reports

Rule references: GOV-06, GOV-07, GOV-08, GOV-12

### Planning activation gate

- Goal ID: `first-principles-delivery-governance-v1`
- Gate ID: `planning-activation`
- Proposed transition: planning review to implementation authorization.
- Delivery identity: reviewed PRD/design/implementation plan.
- Responsible reviewer identity: task-wide independent planning path reviewer.
- Present evidence and cursor: `research/path-review-planning.md`.
- Verdict: `CONTINUE` to user planning review; `task.py start` remained subject
  to later explicit user approval.
- Negative-test omission: complete retry lifecycle.
- Negative-test verdict: `BLOCK` before Chatroom round 2 was incorporated.

### Canonical and integration checkpoints

- Goal ID: `first-principles-delivery-governance-v1`
- Gate IDs: `canonical-contract`, `integration-surfaces`.
- Proposed transition: canonical policy into derived adapters and evidence.
- Delivery identity: current governance worktree.
- Responsible reviewer identity: persistent path reviewer coordinated by the
  main session.
- Superseded evidence cursor: a prior canonical review returned `CONTINUE` at
  SHA-256 prefix `8573af`; later required R2/R3/AC4/AC5 expansions changed the
  canonical bytes, so that hash is not current gate evidence.
- Present evidence and cursor: the same persistent read-only path-review goal
  reviewed the 23-file integration manifest at SHA-256
  `76be94951f8af6467a68320ec69b356228fb252f2734433b9dd46cefea554906`,
  including canonical contract SHA-256
  `f63a130b9b73d805b4f2a7852350138d157618d2a74f5d0bff72e1ac1e946e20`,
  validator SHA-256
  `9cbf9e41164d4890ec5cd1851a453cbabd41a10c1777cadee419b1d9bd039dd9`,
  and governance-record SHA-256
  `6a9bc4a6d329f7dbb701969bc822a27c75f5bd347e4880d37d83b3c8fd811696`.
- Verdict: `CONTINUE` from `integration-surfaces-current` to the independent
  full-scope quality check. No integration claim was rejected or missing;
  completion, commit, and delivery were not evaluated or proven.
- Evidence-update note: recording this verdict necessarily changes this
  governance record's bytes after the reviewed manifest. The canonical identity
  remains unchanged; the validator was subsequently corrected to avoid
  depending on excluded management/index files, so its reviewed identity is
  also superseded for delivery. The final closed file set requires a fresh
  pre-commit verdict.
- Next action: complete the independent full-scope check, assemble the closed
  reproducible file set, obtain the pre-commit path verdict, then dispatch a
  fresh completion auditor.

### Independent full-scope quality check

- Goal ID: `first-principles-delivery-governance-v1`
- Gate ID: `full-scope-quality-check`.
- Responsible role: independent write-capable `trellis-check`; this is not the
  path-review or completion-audit role.
- Reviewed identity: 32-file closed-set SHA-256
  `f881fd5d96881811a4f3750c5e6c398c1d3dabe2572546d63b9e48d4a1bd9dbb`.
- Findings fixed: task evidence and integration cursor; removal of unrelated
  untracked manifest dependencies; clean-checkout-safe optional ownership-map
  inspection; guide-index dependency removal; Ruff formatting; executable
  validator mode; synchronized planning/evidence wording.
- Verification: Ruff check/format passed; governance validator passed with 14
  canonical rules, 12 scenarios, and 2 production-path negative self-tests;
  task context validation passed with 7 entries per manifest; absent-template-
  map simulation, JSON parsing, and scoped whitespace checks passed.
- Heavy checks: intentionally not run because this task changes governance
  documents and a standard-library validator only.
- Verdict: quality checks `CONTINUE`; completion remains unproven pending the
  exact staged-set path gate and fresh completion audit.
- Evidence-update note: recording this result changes the governance record and
  therefore requires a fresh closed-set identity before the pre-commit gate.

### Pre-commit path gate

- Goal ID: `first-principles-delivery-governance-v1`
- Gate ID: `pre-commit-staged-set`.
- Responsible role: the same persistent independent read-only path reviewer.
- Proposed transition: exact staged governance payload to final completion
  audit.
- Delivery identity: 32-file staged-set SHA-256
  `89a2a22b2cddc8b3f8ce974566f723929330f283687b9e99080c9cbaa8cd6bd6`;
  non-self-referential 31-file payload SHA-256 excluding this evidence carrier
  `87d7927e2593169fa34d695e7e4ca0a1b287680ebcbebac11a12f399c8f5a8dd`.
- Authoritative evidence: exact cached name set, no staged/unstaged overlap,
  cached diff check, 14-rule/12-scenario/2-negative-test validator result,
  7+7 context validation, Ruff check/format, and the corrected rollback scope.
- Rejected or missing claims: none for the pre-commit path. Completion remains
  a separate unproven claim.
- Verdict: `CONTINUE` to a fresh completion audit only.
- Evidence-update note: this serialized gate changes only the task evidence
  carrier; the independently reviewed 31-file payload identity remains fixed.

### Corrected evidence-carrier gate

- Goal ID: `first-principles-delivery-governance-v1`.
- Gate ID: `pre-completion-evidence-correction`.
- Proposed transition: corrected staged evidence carrier to fresh completion
  audit.
- Delivery identity: 32-file staged-set SHA-256
  `1cfa94f9e1d61c31b69782eb2a3cf9dbf302c8c9d54135067406a8266420923f`;
  stable 31-file payload SHA-256 excluding this evidence carrier
  `87d7927e2593169fa34d695e7e4ca0a1b287680ebcbebac11a12f399c8f5a8dd`.
- Authoritative evidence: the same persistent read-only path-review goal
  verified the corrected missing-claim statement, exact cached name set, no
  staged/unstaged overlap, scoped files, and current lightweight checks.
- Retry evidence: the first review attempt ended with explicit rate-limit and
  stream-disconnect evidence before any verdict; the coordinator retried the
  same goal and scope automatically, and no `CONTINUE`, `BLOCK`, `ALLOW`, or
  `DENY` was inferred from the failed transport.
- Rejected or missing claims: none for entry into the completion audit.
- Verdict: `CONTINUE` to a fresh completion audit only.
- Evidence-update note: serializing this verdict changes only this evidence
  carrier; the independently reviewed 31-file payload identity remains fixed.

## Failure and Retry Journal

Rule references: GOV-09, GOV-10, GOV-11

- Goal ID: `first-principles-delivery-governance-v1`
- Prior governance phase: `EXECUTE`.
- Operation/action digest: implement reviewed governance surfaces.
- Target worker or service: Codex native `trellis-implement` child.
- Approval intent: unchanged implementation authorization.
- Delivery identity: current governance worktree.
- Idempotency key: not applicable to read/write-local patch continuation; the
  same task and owned paths were preserved.
- Authoritative state-read mechanism: inspect the shared workspace before each
  resumed edit.
- Failure classification: coordinator reported transient stream/rate-limit
  interruptions.
- Attempt history: nine automatic retry notices resumed this same agent goal;
  completed files were retained and not recreated.
- Path-review retry: one later attempt ended before verdict with explicit
  rate-limit and stream-disconnect evidence; the coordinator automatically
  resumed the same persistent review goal and obtained the recorded gate
  verdict without user intervention.
- Completion-audit retry: the fresh auditor's first attempt ended before
  verdict with the same transient evidence; the coordinator automatically
  resumed the same fresh audit goal, delivery identity, scope, and 19-row
  acceptance set, and no verdict was inferred from the failed transport.
- Recovery-audit retry: the final v2 auditor's first attempt likewise ended
  before verdict with rate-limit and stream-disconnect evidence; the same fresh
  audit goal, committed tree, 19-row matrix, and evidence standard resumed
  automatically without a user question or inferred verdict.
- Post-archive deterministic failure: after Trellis moved this task into the
  archive, the committed validator failed because its task-evidence paths were
  fixed to the active-task directory. This was classified as a local validator
  defect, not retried as transport failure. The validator now selects the
  active task when present or the unique archived task with the same slug, and
  safely remaps retained active-task manifest references without weakening
  repository-containment or evidence checks.
- Recovery verification: independent quality review required no further edits;
  archived validation, active-path simulation, unique-archive remapping,
  missing/ambiguous-root rejection, repository-containment rejection, 7+7
  manifest validation, Ruff, and diff checks passed. Corrected validator
  SHA-256: `28b3f9dedd7ec3a7954e7a79691f3f6ebb45d41f2a2f60ba56adf8c510b4008a`.
- Archive commit-scope defect: the Trellis archive auto-commit also staged two
  pre-existing untracked research files from the older capability-release task.
  They are unrelated to this goal. Recovery removes them from Git history and
  restores them as untracked workspace files without changing or deleting
  their contents; the final audit must inspect the rewritten commit boundary.
- Executable-mode defect: post-rewrite Ruff exposed that the validator's Git
  mode was `100644` even though the pre-commit working copy had been executable;
  repository `core.filemode=false` had hidden the mismatch. Recovery records
  mode `100755` explicitly in the index and requires verification from the
  committed tree rather than the mutable working-copy mode.
- Provider request ID: not exposed to this child.
- Backoff basis and resume time: managed by the parent runtime; no exhausted
  attempt window was reported to this child.
- Scheduler/runtime adapter: coordinator-observed Codex/native child retry
  while the parent goal remained active.
- Diagnosis or automatic-resume evidence: retry messages preserved active task,
  goal, scope, acceptance, and file ownership with no user intervention.
- Main-host boundary: this record does not claim repository policy can restart
  a disconnected main conversation.

## Completion Matrix

Rule reference: GOV-13

- Goal ID: `first-principles-delivery-governance-v1`
- Audited delivery identity: HEAD
  `3c0d8555284170188933790ab2ae6fdbd057409b`; tree
  `29dc3843d89fd99fb85ced8aef42b9ff58a7c3da`; work commit
  `4a04a5f75add7bb37ee37a6b9b2465655b98780c`; archive commit
  `9fa970be50d5f1ed7ef89d95c80a3d22faa15da0`; pre-serialization
  evidence-carrier SHA-256
  `cde283dfa11194336bcb89b883a9f80dbf0a10717bea279215b2710beffa86d5`.
- Auditor identity: fresh read-only native agent
  `governance_recovery_completion_audit_v2` under the unchanged goal ID.
- Supersession note: this fresh recovery audit re-evaluated all 19 rows against
  the corrected committed tree and supersedes the earlier pre-archive audit.

| Requirement or constraint ID | Authoritative source | Current evidence | Evidence identity | Status | Auditor rationale |
| --- | --- | --- | --- | --- | --- |
| R1 | `prd.md` R1 | GOV-02, Goal Record, design, and surface research | Canonical `f63a130b9b73d805b4f2a7852350138d157618d2a74f5d0bff72e1ac1e946e20`; PRD `ddb00467d22004e8e1938789a1633fbd0856cf14eceacaf8d499c40aa3d55b4b` | PROVEN | Framing begins from facts and separates facts, assumptions, decisions, evidence, and non-goals. |
| R2 | `prd.md` R2 | GOV-03, complete boundary ledger, TLS fixture, tracked quality contract | Audited tree `29dc3843d89fd99fb85ced8aef42b9ff58a7c3da`; TLS fixture `9a6df8684d286f4741b2d37621fb86acf20a825a7895e2c99ed74ccb9be746aa` | PROVEN | All required boundaries and forbidden inferences are explicit; build evidence cannot authorize product TLS semantics. |
| R3 | `prd.md` R3 | GOV-05/GOV-06, workflow, skill, role cards, bounded Chatroom records | Canonical; workflow `ce393a8e...710d6`; skill `6babef23...79d32`; cards `ddeca852...d65ca` and `34104251...ab3e` | PROVEN | All six roles have non-substitutable authority, output, Goal-mode, persistence, and termination semantics. |
| R4 | `prd.md` R4 | GOV-04/GOV-05, two Chatroom rounds, decision record, live retry | Round 1 `5cbb6b3a...8e293`; round 2 `42ecbeef...21519`; audited carrier | PROVEN | Questions route by ownership; material judgment converges durably; provider turbulence is not escalated. |
| R5 | `prd.md` R5 | GOV-07/GOV-08/GOV-13, transition table, gate template, negative scenarios, path gates | Canonical; template `5ef1589d...6a2e5`; audited carrier | PROVEN | Every phase names inputs, action, stop, recovery, evidence, identity, and distinct approval claims. |
| R6 | `prd.md` R6 | GOV-09 through GOV-12, retry/recovery fixtures, retry journal, live same-goal continuation | Disconnect `fe6b9c8e...51cc8`; 429 `98fbcce6...717a`; 5xx `56fc85a3...48e3`; response loss `5e223c6a...926e`; deterministic CI `d22447eb...1331` | PROVEN | Transients automatically resume the same goal and may enter `WAIT_RETRY`; safe replay is required and deterministic faults are diagnosed. |
| R7 | `prd.md` R7 | Canonical SOP, thin adapters/cards, template, worked example, fixtures, corrected active/archive-aware validator | Validator `28b3f9de...4008a` mode `100755`; worked example `fc54a50b...f0c5`; audited tree `29dc3843...c3da` | PROVEN | The project-local MVP remains executable before and after archive without a general DSL or upstream-default claim. |
| AC1 | `prd.md` AC1 | GOV-01/GOV-02 and Goal Record | Canonical; audited carrier | PROVEN | Observable triggers require decomposition and unsupported abstractions are forbidden. |
| AC2 | `prd.md` AC2 | GOV-03, boundary ledger, TLS fixture, native-TLS/OpenSSL repository evidence | Canonical; TLS fixture `9a6df868...746aa` | PROVEN | ARM/OpenSSL remains a build/transport concern absent independent product evidence. |
| AC3 | `prd.md` AC3 | GOV-05/GOV-06, workflow, skill, cards, Chatroom termination, persistent review | Canonical and audited adapter/card identities | PROVEN | Role triggers, authority, I/O, termination, and Goal-mode dispatch do not overlap. |
| AC4 | `prd.md` AC4 | GOV-07/GOV-08, gate template, irreversible-gate fixture | Canonical; template; gate fixture `7063118a...44316` | PROVEN | Material transitions require explicit falsifiable verdicts bound to exact evidence. |
| AC5 | `prd.md` AC5 | GOV-09/GOV-10, transient and replay fixtures, retry journal, live retry | Canonical and R6 fixture identities | PROVEN | Bounded-window retry, `WAIT_RETRY`, no denial/user escalation, safe replay, and diagnosis are enforced and exercised. |
| AC6 | `prd.md` AC6 | GOV-13, template, auditor card, corrected validator negative self-test, fresh 19-row audit | Canonical; template; auditor card; validator `28b3f9de...4008a` | PROVEN | Missing evidence identity fails validation, and every original claim is independently re-proven. |
| AC7 | `prd.md` AC7 | Worked v0.2.0 reconstruction | Worked example `fc54a50b...f0c5` | PROVEN | The example separates evidence from testimony and retains the rejected TLS migration and equivalent recovery. |
| AC8 | `prd.md` AC8 | GOV-01, simple-edit and ambiguous-architecture fixtures | Canonical; simple `9357ad2a...d1af`; ambiguous `648e27f1...8dc` | PROVEN | Local reversible work stays basic; observed material triggers activate only necessary governance. |
| AC9 | `prd.md` AC9 | Sole-authority declaration, reference-only surfaces, corrected topology validator | Canonical, workflow, skill, template, validator `28b3f9de...4008a` | PROVEN | Only the canonical contract defines GOV-01 through GOV-14; archive resolution adds no policy copy. |
| AC10 | `prd.md` AC10 | Twelve fixtures, scenario-validation record, corrected validator positive/negative checks | Scenario record `5d51ea67...5a31e`; validator `28b3f9de...4008a` | PROVEN | All required and additional boundary/replay scenarios retain positive and evidence-removal cases. |
| Scope guard | `implement.md` scope guard | Rewritten three-commit boundary, clean tracked/index state, preserved untracked research | Work `4a04a5f75add7bb37ee37a6b9b2465655b98780c`; archive `9fa970be50d5f1ed7ef89d95c80a3d22faa15da0`; journal `3c0d8555284170188933790ab2ae6fdbd057409b`; preserved blobs `06ae020c135de49506e59ca7696646361f02c879` and `c5a821ff9cd2161827b3099b840fd18b7caae074` | PROVEN | No product/TLS/CI/release/bootstrap drift; accidentally staged older research was removed from history and preserved untracked. |
| Lightweight verification | `implement.md` steps 7-8 | Post-archive validator, active/archive and failure simulations, diff checks, 7+7 manifests, Ruff | Validator `28b3f9de...4008a` mode `100755`; audited tree `29dc3843...c3da` | PROVEN | All prescribed lightweight checks pass from committed state; no heavyweight task ran. |

- Missing or contradicted claims: none.
- Final verdict: `CONTINUE` to completion.
- Serialization note: this is a faithful copy of the fresh v2 auditor's
  19-row committed-state result. Its fixup changes only the archive evidence
  carrier and downstream commit identities; the work commit and all substantive
  governance surfaces remain unchanged. The persistent reviewer must verify
  this final serialization and rewritten history without causing another
  self-referential evidence rewrite.
