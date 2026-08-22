# Research: Current Trellis governance surfaces and ownership boundaries

- Query: Audit the repository's actual Trellis governance surfaces; determine the canonical source-of-truth options, generated versus project-owned boundaries, duplication/drift risks, minimum workflow/skill/role/template/script changes, and a non-duplicating native-subagent/channel integration.
- Scope: internal repository evidence, with historical/session testimony explicitly separated
- Date: 2026-08-22

## Verdict

**CONTINUE planning; BLOCK task activation.** The repository has enough stable
integration points for a project-local MVP, and no upstream Trellis fork is
needed. The smallest defensible design is one new project-owned normative
contract, thin references from the existing workflow and execution adapters,
task-local evidence instances, and scenario/static checks. Do not copy the
policy into bundled skills or existing implement/check agents.

Task activation is not ready yet: this is a complex multi-deliverable task, but
`design.md` and `implement.md` do not exist, and both context manifests still
contain only their seed rows (`task.json:6`, `implement.jsonl:1`,
`check.jsonl:1`). The stock validator currently reports this state as
`implement.jsonl: ✓ (0 entries)`, `check.jsonl: ✓ (0 entries)`, and overall
success, even though the workflow explicitly says seed-only manifests are not a
planning-ready state (`.trellis/workflow.md:440-465`). That is direct evidence
that a green generic validator is not sufficient completion or phase-transition
evidence.

## Evidence classes

### Repository-verifiable current facts

The following conclusions come from files or repeatable local inspection:

- The active task is `planning` (`task.json:1-27`).
- `.trellis/workflow.md` defines the local phase/routing semantics and its
  workflow-state blocks are the per-turn breadcrumb source
  (`.trellis/workflow.md:99-142,144-164,212-295`).
- Current Codex hooks inject workflow state on each user turn and task context
  only for the three named built-in subagents
  (`.codex/hooks.json:1-26`).
- The stock channel runtime has only `implement` and `check` cards, and channel
  cards do not attach task files automatically
  (`.trellis/agents/implement.md:1-51`, `.trellis/agents/check.md:1-48`,
  `.agents/skills/trellis-channel/references/workers.md:45-64`).
- All 293 entries in `.trellis/.template-hashes.json` existed and matched their
  recorded SHA-256 during this audit. In particular, the current workflow,
  config, scripts, built-in/shared skills, Codex agents, and channel cards are
  still Trellis-managed copies (`.trellis/.template-hashes.json:163-215,262-296`).
  The audit command compared every recorded hash with `sha256sum`; it produced
  no `MISSING` or `MODIFIED` row.
- `.trellis/spec/**` and `.trellis/tasks/**` have no entries in the 293-file
  template hash map. The current config also has no active `registry.spec`
  section (`.trellis/config.yaml:1-158`). They are presently project-owned.
- There is no project-specific skill in any of the installed skill roots;
  `.agents/skills`, `.claude/skills`, `.cursor/skills`, `.opencode/skills`, and
  `.agent/skills` contain only Trellis-named skills.

### Historical records and session testimony

These are useful provenance, but they are not proof of current remote state or
of events not independently retained in the repository:

- The archived v0.2.0 task is marked completed and records a pre-C1 SHA, seven
  logical commit boundaries, and the release-candidate prefix
  (`.trellis/tasks/archive/2026-08/08-21-capability-architecture-release/task.json:1-29`).
- Its planning review says three read-only Goal reviewers initially returned
  `NO START`, caused structural corrections, and split five commits into seven
  reviewable boundaries
  (`.trellis/tasks/archive/2026-08/08-21-capability-architecture-release/research/planning-review.md:1-51`).
- Its Chatroom summary points to channel sequence numbers and records the
  converged and rejected designs
  (`.trellis/tasks/archive/2026-08/08-21-capability-architecture-release/research/chatroom-decisions.md:1-11,13-84`).
  The summary is durable testimony; the referenced home-directory channel event
  log is not part of this repository audit.
- The journal says v0.2.0 shipped from RC5, retained native-tls/OpenSSL, reverted
  Rustls drift, and recovered a draft publication after a no-checkout `gh`
  command lacked repository context
  (`.trellis/workspace/killbus/journal-1.md:96-110`). This is a deliberately
  written session summary, not independent proof of the remote tag, release, or
  CI run.
- The new four-expert synthesis is also session-derived input, not repository
  truth. It is nevertheless consistent with the audited architecture: one
  policy, thin adapters, role separation, instance evidence, and proportional
  activation
  (`research/chatroom-round-1.md:13-72`). Its own preliminary ruling correctly
  deferred file placement until this ownership audit
  (`research/chatroom-round-1.md:74-104`).

No archived file named a durable, phase-by-phase persistent path-reviewer log or
contained its sequence of `CONTINUE/BLOCK` verdicts. The current PRD's claim that
such a reviewer caught the TLS category error (`prd.md:15-35`) is therefore
session testimony unless the original conversation/channel evidence is later
imported. The current source does independently confirm the resulting technical
state: `reqwest` remains on its default native-tls path (`Cargo.toml:6-14`) and
the Alpine builder installs OpenSSL (`Dockerfile:1-18`).

## Current governance surface map

| Surface | Current responsibility | Ownership/update behavior | Governance suitability |
| --- | --- | --- | --- |
| `.trellis/workflow.md` | Phase order, routing, required steps, per-turn workflow-state text | Trellis-managed and hash-tracked; local edits are allowed but become a managed divergence/update conflict | Best universal **routing hook**, poor home for a full project-specific SOP |
| `.trellis/config.yaml` | Session, lifecycle hook, channel guard, Codex dispatch and context limits | Trellis-managed and hash-tracked | Configuration only; its lifecycle hooks warn but do not block (`.trellis/config.yaml:35-51`), so it cannot be the gate authority |
| `.trellis/spec/**` | Project coding contracts and thinking guides | Project-owned in this repository; no template hashes or active registry refresh | Suitable for one project-local governance overlay, provided it references rather than redefines the base Trellis lifecycle |
| `.trellis/tasks/<task>/**` | Per-task requirements, design, plan, research, manifests | Project-owned task instances, later archived | Correct home for goal/boundary/decision/gate/completion evidence instances; not reusable normative policy |
| `.agents/skills/trellis-*` and platform mirrors | Trellis capabilities and entry points | Existing files are hash-tracked generated copies; bundled skills are refreshed across platform roots | Do not put project policy here; a new differently named local skill may be a thin adapter only |
| `.codex/agents/trellis-*` | Native Codex research/implement/check roles | Trellis-managed and hash-tracked | Keep unchanged; custom governance roles would otherwise require new agent files and hook-matcher work |
| `.trellis/agents/{implement,check}.md` | Channel-runtime implement/check roles | Trellis-managed and hash-tracked | Keep unchanged; add new project-local cards for independent governance roles if named channel spawning is desired |
| `.codex/hooks/*`, other platform hooks | Inject task artifacts and workflow-state text | Trellis-managed, hash-tracked, platform-specific | Do not encode policy here; hooks should continue to parse/inject the canonical reference |
| `.trellis/.template-hashes.json` | Records the last template content written by Trellis | Management state; not a policy file | Never edit manually |
| `~/.trellis/channels/**` | Durable channel events outside the repository | User-owned external runtime state | Evidence transport/audit log, not policy SOT |

Two subtleties matter:

1. “Locally editable” does not mean “project-owned.” Both
   `.trellis/workflow.md` and `.trellis/agents/{check,implement}.md` are intended
   customization points, but they are present in the template hash map. A local
   change is preserved through conflict handling, not invisible to
   `trellis update`.
2. Existing platform copies are intentionally not byte-identical in every case.
   For example, the `trellis-update-spec` copies differ only in platform command
   spelling (`/trellis:update-spec`, `/trellis-update-spec`, `/update-spec`).
   Therefore a raw “all copies must hash the same” check would be wrong; semantic
   policy should instead be absent from those adapters or referenced by stable
   rule IDs.

## Code patterns

- **Single-source parsing:** workflow-state hooks parse the tagged blocks in
  `.trellis/workflow.md`; they do not maintain a fallback policy dictionary
  (`.trellis/workflow.md:99-118`). The governance overlay should use the same
  pattern: one normative source, with adapters carrying only references.
- **Manifest-based context transport:** native and pull-based implement agents
  receive project rules through curated JSONL file references
  (`.trellis/workflow.md:473-500`). An activated governance task can reuse this
  transport without copying policy prose into agent cards.
- **Independent role contracts:** current check agents review, mutate, and
  reverify in one role (`.trellis/workflow.md:528-553`). That pattern fits code
  quality, while path review and completion audit require separate read-only
  roles so their verdicts remain independent.
- **Seed-row tolerance:** manifest validation deliberately skips rows without a
  `file` field and reports the count of real entries
  (`.trellis/scripts/common/task_context.py:226-314`). Governance readiness must
  therefore test evidence sufficiency in addition to generic validator success.

## Existing coverage and exact gaps

### What already exists and should be reused

- First-principles decomposition already exists in the planning skill: restate
  the problem, identify truths, challenge assumptions, build only what a truth
  requires, and validate (`.agents/skills/trellis-brainstorm/SKILL.md:84-123`).
- Planning already separates repository-answerable facts from user-owned intent
  and demands a later explicit start approval
  (`.agents/skills/trellis-brainstorm/SKILL.md:16-81`).
- `trellis-check` already checks speculative scope, unrelated files, unnecessary
  abstractions, and wrong-layer workarounds
  (`.agents/skills/trellis-check/SKILL.md:59-71`).
- The workflow already provides task persistence, artifact ordering, native
  subagent context injection, and a final full-scope code check
  (`.trellis/workflow.md:40-76,223-230,473-557`).
- Channel already provides durable multi-round conversations, explicit worker
  identities, audit-oriented raw output, and multiple pressure-test rounds
  (`.agents/skills/trellis-channel/SKILL.md:42-53`,
  `.agents/skills/trellis-channel/references/workflows.md:1-47`).
- `trellis-update-spec` already owns learning capture into executable code
  contracts, while task research and journals preserve task/session history.

### Missing or non-equivalent capabilities

- **No governance activation rule.** Current routing knows planning,
  implementation/check, repeated debugging, and spec update, but not the
  proportional triggers “ambiguous, cross-boundary, long-running, or
  irreversible” (`.trellis/workflow.md:271-295`).
- **No independent path reviewer.** Both native and channel `check` are
  workspace-write and explicitly self-fix mechanical findings
  (`.codex/agents/trellis-check.toml:1-39`, `.trellis/agents/check.md:23-48`).
  This is correct for code quality, but it is not the read-only, independent
  goal/path role required by PRD R3 (`prd.md:59-71`).
- **No distinct completion auditor.** The workflow's final check is a full-scope
  code/spec check, while `finish-work` archives the current active task and
  records a journal (`.trellis/workflow.md:528-557`,
  `.agents/skills/trellis-finish-work/SKILL.md:8-22,53-71`). Neither requires a
  requirement-to-current-evidence matrix before completion.
- **No automatic orchestration retry.** Channel documentation explains how to
  diagnose a rate-limited worker and exposes `error`/timeout/resume primitives,
  but contains no automatic retry scheduler or transient/deterministic
  classifier (`.agents/skills/trellis-channel/references/progress-debugging.md:47-95,121-141`,
  `.agents/skills/trellis-channel/references/workers.md:163-189`). The product's
  Rust retry code is a different boundary and must not be cited as proof of
  agent/provider retry behavior.
- **No durable governance instance.** Task artifacts have requirements and
  research, but no standard goal card, boundary ledger, decision ledger, gate
  history, retry state, or completion matrix.
- **No governance tests.** `task.py validate` validates JSONL syntax/path
  hygiene and explicitly skips seed rows
  (`.trellis/scripts/common/task_context.py:226-314`); it does not validate
  governance activation, role separation, retry classification, gate evidence,
  or completion.

There is also a concrete “knowledge captured but not enforced” example. The
backend quality spec says a no-checkout mutating `gh` command must pass
`--repo`, classifies the missing-context failure as deterministic, and supplies
the correct command (`.trellis/spec/backend/quality-guidelines.md:34-95`). Yet
the current no-checkout publish job still runs
`gh release edit "$GITHUB_REF_NAME" --draft=false` without `--repo`
(`.github/workflows/release.yml:144-154`). This is not a reason to expand the
present research task into a release fix; it is strong evidence that narrative
knowledge without a gate/test can drift from the executable surface.

## Canonical SOT options

| Candidate | Advantages | Decisive problem | Ruling |
| --- | --- | --- | --- |
| Full policy inside `.trellis/workflow.md` | Universally visible; hook-injected phase routing | Hash-tracked upstream template, already 709 lines, and would mix generic Trellis mechanics with project governance | Reject as full SOT; use only a short activation/reference amendment |
| **`.trellis/spec/guides/delivery-governance.md`** | Project-owned, indexed, easy to inject through JSONL, and explicitly within Trellis's documented home for cross-layer thinking rules | Must stay concise and must not redefine the base task lifecycle | **Recommended sole overlay-policy source** |
| Project-local `SKILL.md` | Auto-triggerable and executable as instructions | Installed platforms use several skill roots; copying full policy multiplies authority and drift | Accept only as a thin pointer/entry adapter |
| Platform agent cards | Strong role constraints | Native cards and channel cards are different mechanisms; full policy would be duplicated across them | Accept only thin role adapters |
| `docs/` | Clearly project-owned and readable | Weak Trellis discoverability and easy to mistake for product/user documentation | Viable, but inferior to a Trellis-local contract |
| New custom governance root under `.trellis/` | Project-owned and platform-neutral | Introduces an unindexed Trellis root even though the existing project-owned guide system already fits the policy | Reject for the MVP |

The split is therefore **base-lifecycle authority plus one overlay authority**,
not two competing policy copies. `.trellis/workflow.md` remains authoritative
for Trellis's Plan/Execute/Finish mechanics; the new guide is authoritative only
for delivery-governance activation and behavior. The canonical overlay file
should own stable rule IDs and only these normative matters:
activation/proportionality, facts and authority, phase/gate transitions, role
separation, failure/retry/recovery classification, evidence sufficiency, and
completion. Adapters may quote a one-sentence invariant for safety, but must cite
the rule ID and canonical path rather than restating decision tables.

## Smallest portable project-local MVP

### Required files and changes

1. **One normative overlay policy:** add
   `.trellis/spec/guides/delivery-governance.md`. This is the only place that
   defines trigger logic, role authority, `CONTINUE/BLOCK`, `WAIT_RETRY`, retry
   classes/backoff windows, irreversible gates, recovery, and completion rules.
   Add exactly one link in `.trellis/spec/guides/index.md`; do not restate the
   rules there. This confirms the design draft's proposed ownership split from
   actual update/hash behavior: `.trellis/spec/**` is presently absent from the
   template hash map and is the documented project-specific rule surface, while
   `.trellis/workflow.md` is hash-tracked base machinery.
2. **One instance-template file:** add
   `.trellis/spec/guides/delivery-governance-template.md` containing the goal card,
   boundary ledger, decision record, gate report, failure record, and completion
   matrix. Template fields cite policy rule IDs; they do not define rules.
   Governed tasks copy this to a task-local `governance.md`, which is evidence,
   not authority.
3. **A minimal workflow amendment:** update the phase body and the matching
   `[workflow-state:*]` blocks in `.trellis/workflow.md` to (a) evaluate the
   proportional activation trigger, (b) read the canonical contract when
   activated, (c) require path-review verdicts before material irreversible
   transitions, and (d) require completion-audit evidence before Phase 3.4.
   Keep all actual policy in the canonical file. The workflow itself warns that
   required phase steps and breadcrumb blocks must remain synchronized
   (`.trellis/workflow.md:99-140`). Expect `trellis update` to flag this single
   intentional managed-file divergence.
4. **Two thin channel role cards:** add project-owned
   `.trellis/agents/path-reviewer.md` and
   `.trellis/agents/completion-auditor.md`. They should declare read-only scope,
   required inputs, exact output schema, and termination, then require the
   dispatcher to inject the canonical policy and current task evidence. Do not
   edit or repurpose `.trellis/agents/check.md`.
5. **One thin project-local skill is useful but not policy-bearing:** add a
   uniquely named `.agents/skills/stream-prism-delivery-governance/SKILL.md` for
   the current Codex/shared-skill surface. It should only identify triggers,
   require reading the canonical file, and give native/channel adapter commands.
   It is not required for correctness if workflow routing is always present;
   its value is discoverability and explicit invocation. Do not mirror the full
   policy into `.claude/.cursor/.opencode/.agent` roots. If those platforms must
   expose a native skill immediately, generate/validate pointer-only stubs from
   one source rather than hand-maintaining semantic copies.
6. **Static/scenario verification:** add a project-owned lightweight checker,
   e.g. `scripts/check_delivery_governance.py`, plus six fixtures under
   `tests/governance/`. It should check required policy rule IDs and template
   fields; verify that workflow/skill/cards cite the exact canonical path; reject
   normative retry/gate tables in adapters; and assert the six AC10 scenario
   routes. Keep this outside `.trellis/scripts/`, whose files are all
   hash-tracked upstream templates.

No `.trellis/config.yaml`, built-in Trellis skill, built-in native agent, hook,
or existing implement/check card change is needed for the MVP. In particular,
adding a new native Codex agent name would require either extending the current
`SubagentStart` matcher (which only matches `trellis-implement|trellis-check|trellis-research`,
`.codex/hooks.json:14-21`) or writing a self-loading card. Reusing the existing
native research worker with a bounded reviewer brief, or using a normal native
worker that is explicitly instructed to read the two canonical/task files,
avoids another managed hook change.

### Native subagent and channel mapping without policy duplication

| Concern | Native subagent | `trellis channel` | Shared authority |
| --- | --- | --- | --- |
| Chatroom | Spawn independent bounded workers with different lenses; persist the synthesis in task `research/` | Use a durable multi-round channel and distinct worker handles; stop after convergence | Canonical role/termination rules + task decision record |
| Path review | Reuse a read-only research/default worker, then follow up at each gate with the same task path and latest evidence | Spawn `--agent path-reviewer`; send each gate packet to the same worker/channel | Canonical path-review section + task `governance.md` |
| Completion audit | Dispatch a fresh read-only worker after implementation/check, with the full requirement/evidence matrix | Spawn `--agent completion-auditor` with explicit `--file`/`--jsonl` context | Canonical completion section + task matrix |
| Retry | Coordinator reissues the same bounded operation, preserving goal and idempotency identity | Wrapper observes `error`/timeout, classifies, then resumes/respawns the same logical worker after backoff | Canonical failure matrix + persisted task retry record |

For channel workers, the dispatcher must explicitly pass the canonical policy
and task evidence because agent cards do not auto-attach files. For native
Trellis implement/check agents, put the canonical policy and task governance
record in the task's JSONL manifests when governance is active; the existing
hook/pull mechanisms already transport those files
(`.trellis/workflow.md:473-500`). Do not add policy prose to those manifests;
they are only file references.

### State placement

Do **not** add `WAIT_RETRY` as a new Trellis `task.json.status` in the MVP.
Current routing understands `planning`, `in_progress`, and the effectively dead
`completed` breadcrumb, and adding a status requires synchronized workflow,
hook, and continue-route behavior (`.trellis/workflow.md:120-133,251-269,
673-702`; `.agents/skills/trellis-continue/SKILL.md:28-48`). Persist
`WAIT_RETRY(resume_at)` inside the task-local governance record instead. The
underlying Trellis task remains in its existing phase, so a temporary provider
failure cannot masquerade as task `BLOCKED` or user-decision denial.

The retry record should include operation identity, target worker/service,
failure class, HTTP/provider code, attempt-window count, next resume time,
idempotency identity or external-state probe, and last evidence cursor. A
provider disconnect, 429, or allowlisted 5xx stays transient across exhausted
windows; it schedules a later window without asking the user. A reproducible
permission, contract, code, environment, or workflow defect goes to diagnosis.
The no-checkout `gh` failure above is the canonical deterministic counterexample.

## Concrete scenario-test matrix

| Scenario | Expected route/state | Required evidence | Expected gate result |
| --- | --- | --- | --- |
| Simple reversible edit | Standard Trellis plan/implement/check; governance not activated | Bounded diff and normal tests | `CONTINUE` without Chatroom/path-review ceremony |
| Ambiguous architecture | First-principles goal/boundary work, then multi-round Chatroom | Explicit disagreement, rejected alternatives, durable convergence | `BLOCK` until decision authority/convergence exists |
| Provider `stream disconnected` / 429 / allowlisted 5xx | Retry same operation with bounded backoff; after a window persist `WAIT_RETRY(resume_at)` and schedule the next | Stable goal, attempt history, idempotency or authoritative-state probe | Neither task `BLOCKED` nor user escalation |
| Deterministic CI/workflow defect | Stop replay; diagnose the owning boundary | Reproducible failure and causal evidence | `BLOCK` affected transition until fixed and reverified |
| Pre-tag irreversible gate | Fresh independent path review against exact artifact/revision identity | Complete required-gate evidence for the exact SHA/artifacts | Missing, stale, indirect, or narrower evidence => `BLOCK` |
| Post-verification recovery | Read authoritative external state; allow only an equivalent already-authorized transition | Same tag/commit/artifacts, all preconditions already proven, state query | `CONTINUE` only for equivalent recovery; otherwise `BLOCK` |

Add the TLS category-error fixture as a seventh regression case: an ARM/OpenSSL
build failure may authorize a build-environment correction, not a product HTTP
TLS-backend migration. This directly exercises boundary non-entailment.

## Duplication and drift risks to test explicitly

1. **Policy copied into workflow, skills, cards, or templates.** Reject adapters
   containing normative decision tables instead of canonical rule references.
2. **Code check treated as path review.** Fail if the same worker/role both edits
   implementation and emits the independent gate verdict.
3. **Chatroom treated as authority.** Require the convergence record to identify
   facts, disputed judgment, decision owner, selected/rejected alternatives, and
   termination; expert agreement alone is not proof.
4. **Task status overloaded with retry state.** `WAIT_RETRY` belongs to the
   governance record, not the Trellis lifecycle status.
5. **Partial green accepted as completion.** Require every PRD requirement/AC to
   map to fresh authoritative evidence of matching scope.
6. **Narrative spec not enforced.** The current release `--repo` mismatch is a
   regression fixture for checking code/workflow against the captured rule.
7. **Generated-file overwrite.** Test that the canonical policy, templates, new
   role cards, local skill, checker, and fixtures are absent from
   `.template-hashes.json`; separately document the one intended workflow
   divergence.
8. **Platform prose drift.** If pointer stubs are added to additional skill
   roots, test that their canonical path and rule-set version match, rather than
   demanding byte identity across platform-specific syntax.

## Implementation closure correction

The implementation review found that `.trellis/spec/guides/index.md` is itself
an untracked bootstrap file whose existing links target two other untracked
bootstrap guides. Committing that index only to add governance discoverability
would create dangling links in the governance commit. The final project-local
MVP therefore relies on the required workflow reference and thin local skill
for discovery and leaves the index outside the closed file set. This narrows
the earlier recommendation without changing the single-authority design.

The live `.trellis/.template-hashes.json` ownership map is also generated
management state and remains outside the commit. The validator inspects it when
present, but a clean checkout does not require it; this retained audit is the
authoritative ownership evidence for the implementation decision.

## Files found

- `.trellis/tasks/08-22-first-principles-delivery-governance/prd.md` — current
  goal, requirements, ACs, project-local scope decision, and retry semantics.
- `.trellis/workflow.md` — actual phase/routing and breadcrumb contract.
- `.trellis/config.yaml` — active project settings and non-blocking lifecycle
  hook semantics.
- `.trellis/.template-hashes.json` — generated/managed ownership evidence.
- `.trellis/agents/implement.md`, `.trellis/agents/check.md` — channel runtime
  role cards.
- `.codex/agents/trellis-{research,implement,check}.toml`, `.codex/hooks.json` —
  current native Codex roles and injection matcher.
- `.agents/skills/trellis-{brainstorm,channel,check,continue,finish-work,update-spec,meta}/`
  — current workflow capabilities and ownership guidance.
- `.trellis/tasks/archive/2026-08/08-21-capability-architecture-release/` — v0.2.0
  requirement, design, execution, Chatroom, review, and release-gate records.
- `.trellis/workspace/killbus/journal-1.md` — session-authored v0.2.0 summary.
- `.trellis/spec/backend/quality-guidelines.md` and
  `.github/workflows/release.yml` — current deterministic release-failure rule
  and its still-unfixed executable counterexample.

## Related specs

- `.trellis/spec/guides/index.md:1-25` defines guides as pre-coding thinking
  prompts; a short pointer may be added there, but the governance SOP should not
  be split across this index and the canonical contract.
- `.trellis/spec/backend/quality-guidelines.md:34-95` is the existing executable
  CI/release contract and should remain the authority for the StreamPrism-specific
  `gh --repo` rule. The governance SOP should cite it as an example, not copy it.

## External references

None used. This audit concerns the checked-out Trellis v0.6.15 project surfaces
(`.trellis/.version:1`) and deliberately does not infer upstream behavior beyond
the local generated files and their bundled ownership documentation.

## Caveats / Not Found

- No Git operation or remote API query was performed, per research-role scope.
  Remote v0.2.0 tag/release/CI facts therefore remain unverified here.
- The original persistent reviewer transcript/verdict sequence was not found in
  the repository. Import it only if its exact evidence is needed for the worked
  example; otherwise label the example as reconstructed from task/journal
  records.
- Automatic recovery from a **main conversation transport disconnect** is a
  host/orchestrator capability. Repository policy can require and record retry,
  and a channel wrapper can automate worker retry, but project Markdown cannot
  force a closed external host to restart a lost main-session stream. Acceptance
  must therefore test each supported adapter separately and must not claim
  platform-wide enforcement from the policy document alone.
- `.trellis/workflow.md:140-141,704-709` points to
  `.trellis/spec/cli/backend/workflow-state-contract.md` and
  `.trellis/scripts/inject-workflow-state.py`, neither of which exists at those
  paths in this repository; actual hooks are platform-local (for example
  `.codex/hooks/inject-workflow-state.py`). This is another reason to keep the
  new policy outside generated workflow prose and to validate references.
