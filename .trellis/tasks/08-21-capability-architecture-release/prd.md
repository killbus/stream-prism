# Capability architecture v0.2.0 release

## Goal

Replace the closed `ProviderManifest`/`OutputProfile` execution model with a
fixed, typed `Resolve -> Present -> Render` control plane and ship the result as
a verified GitHub `v0.2.0` release.

Users submit a resource plus playback requirements and receive either complete
playback metadata or a safe temporary redirect. Capability meaning must remain
independent from hosting: production HLS is RPC-hosted in v0.2.0, while contract
tests prove that separate artifact-bound builtin-test and RPC descriptors can
implement the same capability definition/fingerprints without changing the
resolver or API.

## Background and confirmed facts

- Modern yt-dlp results may contain multiple source representations. One source
  can contain audio and video streams, or separate source representations can
  carry them; `muxed` is not a fundamental media kind.
- A reconnect-safe, seekable HLS VOD result is a finite published playlist with
  stable independently retrievable segments. An endless mux stream is not
  sufficient.
- Current Core types own accidental implementation concepts: provider-wide
  feed/stream mappings, `MediaRole::Muxed`, `OutputProfile`, `operation: mux`,
  and a provider-owned `media_processor`. The architecture audit supersedes
  earlier schema proposals.
- The stable product flow is `Resolve -> Present -> Render`; no observed workload
  justifies a user-authored DAG.
- The current public routes are `/v1/play`, `/v1/resolve`, `/feed/rss`, and
  `/feed/m3u`; all are intentionally removed in v0.2.0.
- Emby for Kodi Next Gen remains a user-owned downstream test. Core release
  acceptance still requires a real, conforming RPC HLS smoke before tagging.

## Requirements

### R1: Stable typed control-plane contracts

- Define versioned `ResourceRef`, `MediaAsset`, `PresentationRequirements`,
  `PresentationRef`, and `Delivery` contracts plus Resolve, Present, and Render
  ports.
- Model an asset as source representations containing typed audio/video stream
  descriptions. Do not encode `muxed`, direct/composite, yt-dlp fields, or
  positional source semantics in Core IR.
- Every representation carries bounded non-secret source capabilities and
  trusted provenance: duration knowledge, random-access/reconnect support,
  direct-deliverability, and stable lifetime. `unknown` never entails a required
  guarantee.
- Requirements are positive one-sided constraints (`any` or `required`), not
  ambiguous booleans. Media-type acceptance and minimum lifetime are explicit.
- Present descriptors use a closed typed input contract limited to a
  representation-count range, a non-empty required aggregate stream-kind set
  drawn from audio/video, and per-source `any|required` facts plus an optional
  minimum stable lifetime. Their guarantee basis is exactly conformance or
  preservation of one sole source. Both bases feed one generic entailment path;
  its sole v0.2 variant is `PositiveRequirementsV1`, which executes a positive
  conjunction rather than an operator-provided rule. Implementation/capability
  switches, callbacks, arbitrary predicates, and config DSLs are forbidden.
- Source and presentation locators are request-scoped leases. Internal locator
  types are not serializable. A Resolve-issued source lease is audience-neutral;
  after selection Registry derives an unforgeable request-scoped invocation
  grant pinned to implementation/revision, exact RPC origin or builtin
  entrypoint, generations, and effects. Materialization requires both, and only
  the private RPC DTO carries the exact `allowed_recipient` origin.
- The request context carries security scope, request-local idempotency seed,
  cancellation, one absolute deadline, generation pins, and effect grants.

### R2: Governed capability selection and trust

- Keep capability definitions, implementation descriptors, deployment bindings,
  and named presets as four separate concerns.
- Capability definitions come from the Core release or an operator trust store
  with trusted provenance and a canonical content digest over the full semantic
  definition. Implementation descriptors and operator-trusted signed/allowlisted
  conformance records bind that definition digest as well as implementation ID,
  revision, artifact digest, fingerprints, typed input/guarantee semantics, and
  suite digest.
- A deployment binding only enables/pins/invokes a trusted descriptor and adds
  endpoint, secret/effect grants, limits, and order. An RPC handshake may prove
  runtime identity equals the expected record; it cannot create or strengthen
  capabilities or conformance evidence.
- Create one immutable registry snapshot at startup. Selection is deterministic
  within its generation and records typed select/reject reasons.
- Runtime availability may remove a candidate, but it may not weaken requested
  guarantees, cross an implementation revision, or silently fall back after a
  selection is sealed. A contract violation quarantines the revision and
  advances availability generation.

### R3: Production implementations for the playback job

- Implement a dedicated yt-dlp HTTP Resolver with bounded typed wrapper structs.
  Its YouTube request explicitly asks for strict best-video + best-audio and
  rejects missing, duplicate, or ambiguous stream descriptions. Core never
  interprets JSONPath or indexes `requested_formats`.
- The Resolver may also describe a single source representation containing both
  audio and video when the upstream result proves it; this is data, not a Core
  `muxed` branch.
- Implement direct Present for a headerless, publicly deliverable representation
  whose trusted source evidence entails all requirements. Otherwise it rejects.
- Implement RPC HLS Present v2 for every supported representation set, including
  one A/V representation or separate audio/video representations. Both Present
  implementations use the same port, but they do not claim the same capability.
- Define a clean, exact Present v2 handshake, execution, error, bounds, and
  canonicalization contract. It must not wrap or rename processor v1.
- Provide a reference Present v2 conformance service/test harness outside the
  Core execution path. GitHub release preflight must use real media input and
  ffmpeg (or equivalent data-plane execution) to verify VOD/ENDLIST, GET/HEAD,
  middle/end seek, reconnect, and lifetime twice before a tag is allowed.
- v0.2.0 supports builtin and RPC hosting only. Native DSO is forbidden; WASI
  and any processor-v1 adapter are deferred.

### R4: Public API and deployment UX

- `POST /v2/present` accepts `resource.url` plus either an optional named preset
  or inline requirements. Preset and requirements are mutually exclusive; an
  omitted preset uses the configured default.
- Inline requirements are limited to accepted media types, finite duration,
  random access, reconnect, and minimum lifetime. Public requests never select
  implementation IDs, revisions, endpoints, plugins, or transports.
- Success contains `url`, `media_type`, `expires_at`, and proven `guarantees`.
  `expires_at` is nullable only when trusted evidence says unbounded; unknown
  lifetime is never returned as unbounded.
- `GET /v2/play/{scheme}/{authority}/{path...}` preserves the target query,
  uses the default play preset, and returns safe `307` with private/no-store
  caching.
- Errors use RFC 9457 `application/problem+json` and an exhaustive stable mapping
  for invalid request, not found/no resolver, unsatisfied, expired, effect
  denied, upstream authorization/failure, overload/unavailable, deadline,
  contract violation, and deployment-invalid states.
- Provide `validate --config`, `/health/live`, `/health/ready`, and bounded-label
  Prometheus `/metrics`. Only CLI/operator logs expose precise config paths;
  unauthenticated readiness returns safe codes.
- Deployment configuration owns trusted artifacts, bindings, secrets, resource /
  playback origin policies, deadlines, retry/circuit values, admission limits,
  presets, and `default_play_preset`.

### R5: Bounded performance, security, and diagnostics

- v0.2.0 has one global inflight bound and one inflight+FIFO bound per selected
  implementation. Tenant/capability quotas are deferred until a trusted tenant
  identity and starvation-free scheduler are designed.
- A single admission coordinator never holds an execution permit while queued.
  Queue tickets are bounded, fair within an implementation, cancelled on drop,
  and atomically recheck global+implementation capacity when awakened. Do not
  create a worker task per queued request.
- The service layer alone owns retry/backoff/circuit and public error mapping.
  Resolver/presenter transports perform exactly one attempt. Retry-relevant
  failures carry only the private `TransportAttemptObservation::Disconnect` or
  `HttpStatus { status, retry_after }`; adapters never retry, sleep, or mutate
  operational state.
- Queue wait, calls, retry backoff, and result validation consume one absolute
  total deadline. Retry only disconnects and 429/502/503/504 while retaining the
  same canonical bytes, request-local idempotency key, implementation revision,
  and registry generation.
- Source leases bind URL origin, header allowlist, expiry, auth scope, and a
  non-authorizing allowed-effects ceiling, but remain audience-neutral. RPC or
  builtin materialization occurs only after selection by combining the lease
  with the Registry-issued invocation grant; redirects are disabled or strip
  all credentials when origin changes. Direct delivery rejects sources
  requiring headers. Playback response origins are allowlisted.
- Resource hosts are allowlisted by the resolver binding; IP literals, userinfo,
  invalid ports, and unapproved hosts are rejected before calling the wrapper.
- Logs/traces may include bounded correlation and generation/implementation /
  attempt/queue/duration/status/error fields. URLs, query strings, headers,
  locators, bodies, secrets, request IDs, and tenant-like values never become
  metric labels. Tests use sentinel secrets to prove absence.

### R6: Breaking migration

- Delete `/v1/*`, `/feed/rss`, and `/feed/m3u`; remove `ProviderManifest`,
  `MediaRole::Muxed`, `OutputProfile`, processor v1, universal mapping/formatter
  paths, `PROVIDERS_DIR`, old dependencies, schemas, provider YAML, debug
  examples, and the old container volume.
- Do not retain aliases, config translation, compatibility shims, dormant old
  modules, or a dual execution path.
- Release notes start with `BREAKING` and include config migration, a `.strm`
  `/v1/play` to `/v2/play` replacement command, minimal Compose, RSS/M3U
  deferral, and the external presenter ownership boundary.

### R7: Release delivery and commit history

- Use seven ordered logical commits:
  1. RFC, public/wire schemas, task planning, and preserved conformance facts;
  2. domain IR, ports, trusted registry, and deterministic selection;
  3. yt-dlp Resolver, direct Present, and Render implementations;
  4. single-attempt RPC Present v2 and lease materialization;
  5. config/secrets, admission, total deadline, retry/circuit, readiness, and
     telemetry substrate;
  6. v2 API cutover, problem mapping, legacy/config/dependency removal, and
     migration tests;
  7. version, release preflight, workflows, container/release docs, and metadata.
- Review corrections use `fixup! <owning SHA>` and non-interactive autosquash
  against the recorded pre-C1 SHA before each release-candidate push. Do not
  amend, force-push, or mix unrelated Trellis/bootstrap files into these commits.
- Avoid heavyweight local work. Run focused local format/static/unit checks;
  use GitHub for full CI, real-media conformance, five-target preflight, and
  multi-architecture image build.
- Push an immutable, uniquely named release-candidate ref first; require CI,
  Docker, release-preflight, and two-stage HLS conformance on that exact SHA.
  Failed candidates are not rewritten: create owning fixups, autosquash locally,
  and push a new candidate ref. Fast-forward `main` only to a green candidate,
  then rerun/confirm main gates and create annotated `v0.2.0`. Never move a tag.
- Release creation is draft-first and publishes only after all five unique
  archives and checksums are verified. Tag and release SHA must equal remote
  `main`.

## Acceptance criteria

- [ ] AC1: Core has typed versioned IRs and three ports but no `OutputProfile`,
  `MediaRole::Muxed`, direct/composite branch, provider-owned processor,
  generic JSONPath mapping, requested-format positional indexing, or
  capability-specific route match.
- [ ] AC2: A representation with A+V streams and two representations with
  separate A/V are handled through the same IR and closed
  `PresentInputContract`. `Conformance` and `PreserveSoleSource` produce the
  same candidate-guarantee type and use the closed executable
  `PositiveRequirementsV1` entailment rule. Unknown source evidence cannot
  satisfy required finite/random-access/reconnect/lifetime or per-source
  positive facts, and no operator-provided rule, implementation/capability
  switch, callback, or DSL is present.
- [ ] AC3: Registry generation is stable; trusted definition, descriptor,
  conformance record, binding, and preset roles are distinct. Definition
  provenance/content digest and the descriptor/record bindings cover the full
  semantic definition; handshake cannot self-assert guarantees. Selection and
  rejection are deterministic/explainable and derive an unforgeable invocation
  grant pinned to implementation/revision, exact RPC origin or builtin
  entrypoint, generations, and effects.
- [ ] AC4: Direct and HLS RPC implement Present@1. A test-only builtin HLS
  adapter and RPC HLS adapter have separate trusted descriptors, records, and
  artifact digests but bind the same full HLS semantic-definition digest, schema
  fingerprints, typed input/guarantee rules, and suite. Rebinding changes
  descriptor plus binding, not resolver/API/definition; Direct and HLS are not
  conflated.
- [ ] AC5: Strict yt-dlp split fixtures produce source representations without
  positional Core logic; the media-server preset selects RPC HLS for supported
  one-source or split-source assets. Direct never calls RPC and only succeeds
  with sufficient trusted evidence.
- [ ] AC6: Contract tests cover valid, incompatible, unknown evidence, expired,
  effect denied, unauthorized, overloaded, retryable, timeout, invalid result,
  quarantine, fixed revision/idempotency, audience-neutral source leases,
  lease-plus-grant materialization for RPC and builtin, private single-attempt
  transport observations, service-only retry, and no semantic fallback.
- [ ] AC7: `POST /v2/present` and `GET /v2/play/...` satisfy frozen schemas;
  play returns 307 with `Cache-Control: no-store, private`; every `/v1/*` and
  feed route is unregistered and tested removed.
- [ ] AC8: `validate` fails with safe path-specific operator diagnostics for
  missing trust record/binding/secret, incompatible handshake, bad bounds/origin,
  or a preset with no candidate. Liveness is process-only; readiness is safe.
- [ ] AC9: Admission tests prove bounded queue size, cancellation cleanup, no
  queued permit hoarding, no unbounded tasks, and that a saturated implementation
  does not block another implementation when global capacity exists.
- [ ] AC10: Deadline/retry/circuit tests include queue/attempt/backoff/validation,
  byte-identical retry bodies and keys, retry classification, open/half-open,
  and contract-violation quarantine. Metrics scrape tests trigger success,
  retry, overload, queue, circuit open/half-open, and quarantine; assert named
  counters/gauges/histograms change and return to zero where required. Sentinel
  tests prove secrets/locators never appear in responses, logs, traces, or labels.
- [ ] AC11: A GitHub preflight on the exact candidate SHA completes five-target
  dry-run archives, then builds the reference presenter, directly runs the
  real-media suite, records its artifact/record/report digests, configures Core
  with that trusted record, and runs the end-to-end RPC HLS/307 flow twice.
  VOD/ENDLIST, HEAD/GET, middle/end seek, reconnect, and lifetime are verified.
  The gate cannot be waived; unavailable service/media tooling means no tag.
- [ ] AC12: GitHub CI and Docker are green on that SHA; then GitHub Release
  `v0.2.0` publishes from draft with release/migration notes, four unique
  Linux/macOS tarballs, one Windows zip, and matching SHA256 checksums.
- [ ] AC13: GHCR `v0.2.0` and `latest` are verified OCI indexes containing
  linux/amd64 and linux/arm64. Docker Hub is required only when both credentials
  exist; missing either is an accepted documented skip.
- [ ] AC14: Before main, each immutable candidate contains seven autosquashed
  concern-owned commits with correct paths and no bootstrap files. Main is
  fast-forwarded to the green candidate. If a genuinely main-only failure still
  occurs, release correctness wins: add a forward fix owned by one concern,
  rerun all gates, and retain it rather than rewriting published main. The tag
  equals the final green remote-main SHA.

## Out of scope

- Generic user-authored DAGs or an operator/workflow engine.
- RSS, M3U, feed/item, or a Catalog port in v0.2.0.
- DASH, LL-HLS, or a universal HTTP/JSON mapping DSL.
- WASI hosting, native dynamic libraries, or a Core-side processor-v1 adapter.
- Tenant/capability quota hierarchy before trusted identity and fair scheduling.
- Cross-request media job caching; idempotency is request-local retry identity.
- Automated Emby/Kodi installation or conformance. The user performs that final
  downstream acceptance against the released `.strm` URL.

## Evidence

- Architecture authority:
  `.trellis/tasks/archive/2026-08/07-08-team-a-systematic-audit/core-capability-architecture-audit.md`
- Converged review: project channel `capability-release`, seq 5–8 and the
  contract-boundary correction at seq 10, plus the goal-driven planning review
  recorded in task research.
- Legacy safety/HLS baseline: `docs/media-processor-protocol.md` and
  `.trellis/tasks/08-21-capability-architecture-release/research/legacy-contract-preservation.md`.
