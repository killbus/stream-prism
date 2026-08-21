# Capability architecture v0.2.0 implementation plan

## Execution and history rules

- Record the pre-C1 SHA. Keep the seven commit boundaries below; task archive
  and final journal are operational records and do not become an eighth product
  commit.
- Stage only named task/product files. Preserve unrelated untracked
  Trellis/bootstrap files.
- Review corrections use `git commit --fixup=<owning-sha>`. Before each immutable
  release-candidate push, run
  `GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash <pre-C1-sha>`, inspect seven
  logical commits/path ownership, fetch origin, and require no divergence. Do
  not amend or force-push; failed candidate refs are replaced by a new name.
- Locally run focused format/static/unit checks only. Full CI, five-target
  preflight, real-media conformance, and multi-arch images run on GitHub.

## C1 — RFC, schemas, and planning evidence

- [ ] Add the capability RFC with the four IRs, three ports, trust direction,
  evidence/lease model, requirement truth table, selection rules, complete error
  taxonomy, bounds table, circuit state machine, and release gates.
- [ ] Freeze strict JSON Schemas/fixtures for `/v2/present`, problem details,
  Present RPC v2 handshake/request/success/error, canonicalization, headers,
  routes, and size/count/deadline formats.
- [ ] Replace processor-v1 docs with a superseded notice and retain only explicit
  historical security/HLS facts in the RFC/research.
- [ ] Include final task planning/research artifacts in C1.
- [ ] Validate JSON/Schema examples and inspect staged paths; no Rust build.

## C2 — Domain, ports, trust registry, and selection

- [ ] Implement representations/streams, three-state source caps, evidence,
  audience-neutral non-serializable vault leases, positive requirements,
  guarantees, delivery, request context, and typed errors.
- [ ] Implement Resolve/Present/Render traits and effect declarations.
- [ ] Implement the closed `PresentInputContract` with a representation-count
  range, `aggregate_required_streams` set, and typed `source_facts`, plus
  `PresentGuaranteeBasis::{Conformance, PreserveSoleSource}` and one uniform
  `EntailmentRule::PositiveRequirementsV1` path. Add no operator-provided rule,
  implementation/capability switches, callbacks, or predicate DSL.
- [ ] Implement trusted definitions with provenance/full semantic content
  digests, port-specific descriptors and allowlisted/signed conformance records
  bound to the corresponding digest, bindings, top-level presets, normalized
  immutable registry generation, availability generation, deterministic
  entailment/rejection, sealed revision, and quarantine transition.
- [ ] Derive an unforgeable invocation grant only after selection, pinning the
  implementation/revision, exact RPC origin or builtin entrypoint, registry /
  availability generations, and effects; Resolve cannot mint recipient access.
- [ ] Unit-test A+V-one-representation and split representations, unknown evidence,
  input-contract matching, both guarantee bases through the same requirement
  truth table, stable generation, full-definition trust mismatch, deterministic
  order/reasons, invocation-grant scope, availability filtering, and quarantine.
- [ ] Keep modules disconnected from public routes.
- [ ] Focused checks: format plus domain/registry unit tests.

## C3 — yt-dlp Resolver, Direct Present, and Render

- [ ] Implement dedicated bounded wrapper DTOs and exact resource-host policy.
  The wrapper HTTP adapter performs exactly one attempt and may attach only the
  private typed `TransportAttemptObservation::Disconnect` or `HttpStatus` retry
  signal; it does not retry, sleep, mutate operational state, or project public
  errors.
- [ ] Send explicit YouTube best-video + best-audio selection; reject wrapper
  execution failure, missing/duplicate/ambiguous streams, invalid locators, and
  unsafe header/origin data. Emit representations/caps/evidence/vault leases.
- [ ] Implement Direct Present only for one headerless representation whose
  trusted evidence entails requirements and direct/origin policy.
- [ ] Implement metadata and redirect Render with public-field projection,
  headerless playback-origin validation, 307 and private/no-store cache.
- [ ] Test wrapper envelopes, private single-attempt resolver observations,
  strict split and one A/V representation, no positional mapping, unknown
  evidence rejection, direct bypass, unsafe origin/header rejection,
  nullable-unbounded expiry, and secret-safe diagnostics.
- [ ] Focused checks: format and resolver/direct/render tests.

## C4 — single-attempt Present RPC v2

- [ ] Implement normalized runtime binding input and `SecretResolver` /
  `LeaseMaterializer` traits with deterministic mocks. Materialization combines
  an audience-neutral lease with the Registry-issued grant and only the RPC DTO
  contains the exact `allowed_recipient`; config parsing waits for C5.
- [ ] Implement strict handshake identity comparison against the trusted local
  descriptor/record; remote claims cannot create guarantees.
- [ ] Implement one execution attempt with RFC 8785 canonical bytes, request-local
  idempotency key, exact stored retry buffer, disabled redirects, TLS/origin /
  audience/effect validation and bounded bodies/headers. Retry-relevant failures
  may attach the private typed `TransportAttemptObservation::Disconnect` or
  `HttpStatus { status, retry_after }`; the adapter does not retry, sleep, mutate
  circuits, or project public errors.
- [ ] Accept all HLS descriptor-supported representation sets. Revalidate
  response origin, guarantees, expiry, and lifetime; surface contract violation
  for quarantine by the service.
- [ ] Add a hosting-neutrality proof: separate artifact-bound builtin-test and
  RPC descriptors/records implement the same capability definition/fingerprints /
  guarantees/suite while resolver and API remain unchanged.
- [ ] Test handshake mismatch, lease-plus-grant materialization scope for exact
  RPC origin and builtin entrypoint, cross-origin credential stripping/rejection,
  byte-identical request, typed single-attempt retry observations,
  malformed/oversized request/response, every frozen error code/status pair and
  mismatch, unauthorized, wrong guarantee/expiry/origin, and no body/secret
  logging.
- [ ] Focused checks: format and RPC/lease/contract tests. No retry tests here.

## C5 — operational substrate

- [ ] Implement versioned deployment config/trust store, `env://` secret refs,
  host/origin/effect policies, bounds/relationship checks, bindings, presets,
  and `default_play_preset`.
- [ ] Implement `validate --config`, shared startup snapshot/handshake validation,
  safe operator diagnostics, `/health/live`, `/health/ready`, and availability
  state.
- [ ] Implement the single admission coordinator: global+implementation atomic
  execution acquisition, bounded per-implementation fair ticket queue, no
  queued permit holding, cancellation/drop cleanup, and no per-ticket task.
- [ ] Implement the fixed pipeline service, one absolute deadline, private
  transport-observation classification, and sole ownership of retry/backoff /
  Retry-After/circuit/open-half-open/quarantine and public error projection.
- [ ] Implement the nine frozen Prometheus series and structured tracing with
  the bounded label/field allowlists.
- [ ] Test invalid config paths/bounds/secrets/trust/handshake/preset; saturation
  isolation between implementations; queue bound/cancel/deadline; exact retry
  identity/revision; status classification; circuit transitions; quarantine;
  readiness changes; and scrape assertions for each named metric (increment,
  zero cleanup, state transition) plus sentinel absence from response/log/trace /
  metric labels.
- [ ] Focused checks: format and config/admission/service/readiness/telemetry tests.

## C6 — v2 API cutover and legacy deletion

- [ ] Add strict `POST /v2/present` preset/inline/default behavior and response
  schema, plus `GET /v2/play/*target` raw path/query preservation and 307.
- [ ] Implement the exhaustive RFC 9457 problem table and safe details.
- [ ] Wire only the new fixed pipeline/config. Delete all `/v1/*`, RSS/M3U,
  feed/item, provider/mapper/processor/formatter modules, manifests/schemas/YAML,
  debug example, old env/volume, and dead dependencies such as `rss` and
  `serde_json_path`. Reject old config keys; keep no dormant compatibility path.
- [ ] Update/replace integration tests and project specs so no live documentation
  describes v1 behavior.
- [ ] Test public success, mutual exclusion/unknown fields, all problem variants,
  exact cache/redirect behavior, all old routes as 404, old config rejection,
  and repository searches for every forbidden legacy symbol/path/dependency.
- [ ] Focused checks: format, routing/config/migration tests, and explicit `rg`
  legacy audit.

## C7 — release preflight, version, workflows, and docs

- [ ] Set Cargo/release version `0.2.0`; update README, minimal Compose, v2 config,
  `.strm` migration command, RPC ownership, metrics/health, and breaking notes.
- [ ] Add an integration-only reference Present v2 service/harness. Preflight
  first builds/digests it and directly runs real split A/V + ffmpeg/equivalent,
  emitting an allowlisted conformance record/report bound to the artifact and
  SHA; only then configure Core with that record and run the HLS/307 flow twice.
  Check VOD/ENDLIST, MIME, HEAD/GET, middle/end seek, reconnect, lifetime, and
  retain artifact/record/report digests. No waiver is permitted.
- [ ] Add release-preflight on main SHA for all five targets before tag. Use
  target-qualified names and locked dependencies; retain artifacts/evidence.
- [ ] Change tag release to verify tag commit equals remote main, build/reuse
  preflighted assets, create a draft with changelog, upload four unique Unix
  tarballs + one Windows zip and five SHA256 checksums, verify them, then publish.
- [ ] Add Docker raw ref-name so `v0.2.0` and `latest` retain the `v`; preserve
  credential-gated Docker Hub without exposing secrets.
- [ ] Parse workflow YAML and run lightweight metadata/schema tests locally.
  Cross-target compilation, ffmpeg conformance, and multi-arch builds stay on
  GitHub.

## Review, fixup, candidate, and main push

- [ ] Dispatch Trellis check with PRD/design/plan, curated context, exact diff,
  and checks already run. Convert accepted findings into owning fixups and rerun
  the smallest test set. Run a final full-scope check after fixes.
- [ ] Autosquash against pre-C1 SHA; verify seven logical product commits,
  ownership, no unrelated files, and clean intended worktree.
- [ ] `git fetch origin`; require local history is a fast-forward of remote main.
- [ ] Push a new immutable `release-candidate/v0.2.0-N` ref without force.
  Workflows must run the same CI, Docker, release-preflight, and real HLS gates
  intended for main on that exact SHA. If it fails, create owning fixups,
  autosquash locally, and use a new `N`; never rewrite the candidate.
- [ ] Fast-forward main only to the green candidate and confirm the same gates.
  429/5xx/stream monitoring failures use
  bounded exponential backoff+jitter; 403 waits only for real rate-limit reset,
  otherwise fails as permissions.
- [ ] If a genuinely main-only substantive failure occurs despite candidate
  parity, add a concern-owned forward fix and rerun every gate. Do not rewrite
  published main merely to preserve an exact commit count.

## Tag and publication

- [ ] Only after all main-SHA gates pass, create annotated `v0.2.0`; verify tag
  commit equals remote main; push only the tag.
- [ ] Monitor Release/Docker tag workflows. Download all assets and run checksum
  verification; assert exactly five archives/five checksums and release notes.
- [ ] Inspect GHCR `v0.2.0` and `latest` and assert amd64+arm64 manifests/digests.
  Check Docker Hub only when both credentials were present according to workflow
  evidence.
- [ ] Never retag. Rerun transient jobs on the same SHA; use v0.2.1 for a real
  post-tag defect.

## Rollback points

- C2–C4 are initially disconnected and individually revertible.
- C5 operational wiring can be reverted without reviving public v1 routes until
  C6 lands.
- Before tag, revert C6/C7 or earlier dependent commits, rerun gates, and reassess.
- After tag, preserve the immutable release record and correct forward.
