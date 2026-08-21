# Capability architecture v0.2.0 design

## 1. Boundary and dependency direction

Core is a stateless media control plane. It passes typed descriptions and
request-scoped leases; it does not proxy media bytes, accept public ffmpeg
arguments, or own HLS storage.

```text
ResourceRef -> Resolve@1 -> MediaAsset@1
             -> Present@1(requirements) -> PresentationRef@1
             -> Render@1(delivery) -> Delivery@1
```

Suggested modules, with dependencies flowing from right to left only where
shown:

```text
domain <- ports <- registry <- service <- routes/main
                 ^          ^
                 |          +-- config, admission, readiness, telemetry
                 +-- resolver, presenter, renderer implementations
```

Routes depend on the pipeline service, never on concrete implementations.
Concrete implementations depend on domain/ports, never on public HTTP DTOs.

## 2. Domain model

### 2.1 Resource and source representations

```text
ResourceRef@1
  url: validated HTTP(S) identity

MediaAsset@1
  asset_id: request-scoped opaque resolution identity
  revision: optional resolver evidence digest (not a cache key)
  auth_scope_digest: non-secret digest
  representations[]:
    id: bounded opaque ID
    locator: non-serializable SourceLease handle
    media_type?: standard MIME
    streams[]:
      type: audio | video
      codec?: bounded codec string
    capabilities: SourceCapabilities
    evidence: CapabilityEvidence

SourceCapabilities
  duration: unknown | finite | open
  random_access: unknown | supported | unsupported
  reconnect: unknown | supported | unsupported
  direct_delivery: unknown | supported | unsupported
  stable_lifetime: unknown | until(timestamp) | unbounded

CapabilityEvidence
  issuer_implementation_id
  issuer_revision
  method: trusted_fixture | wrapper_contract | probe | signed_metadata
  digest
```

A representation may contain both audio and video streams or a single stream.
There is no `muxed` kind and Core does not classify assets as direct/composite.
The trusted Resolver is responsible for valid evidence. Unknown does not entail
any positive requirement.

### 2.2 Requirements and guarantees

```text
RequirementLevel = any | required

PresentationRequirements@1
  accepted_media_types[]
  finite: RequirementLevel
  random_access: RequirementLevel
  reconnect: RequirementLevel
  minimum_lifetime_seconds: bounded u64

PresentationGuarantees@1
  finite: bool
  random_access: bool
  reconnect: bool
  stable_lifetime: until(timestamp) | unbounded

PresentationRef@1
  locator: non-serializable PresentationLease handle
  media_type
  guarantees
  expires_at: timestamp | null
```

`any` does not require either true or false. `required` requires proven true.
Accepted media types must intersect. Minimum lifetime is evaluated once during
selection and again after execution. `expires_at: null` means proven unbounded,
never unknown.

Each Present descriptor carries a closed `PresentInputContract@1` containing
only a bounded representation-count range, a non-empty aggregate
required-stream-kind set drawn from audio/video, and closed per-source
requirements. The per-source fields finite, random access, reconnect, direct
delivery, and headerless are
each `any | required`; stable lifetime is `any | at_least_seconds(N)`. Required
aggregate kinds must occur somewhere in the asset, while each required source
fact and lifetime minimum must be proved for every representation. False,
unsupported, expired, missing, and unknown never match a positive requirement.
Arbitrary predicates, implementation or capability switches, expressions, and
configuration DSLs are forbidden.

`PresentGuaranteeBasis@1` is exactly `Conformance` or
`PreserveSoleSource`. `Conformance` uses only guarantees bound by the trusted
definition, descriptor, and conformance record. `PreserveSoleSource` requires
an exactly-one-representation input contract and may copy only that source's
proved media type, duration, random-access, reconnect, and lifetime facts.
Both produce the same candidate-guarantee type and use one generic entailment
path; Registry does not branch on implementation, capability, or hosting IDs.
`EntailmentRule` is a closed executable enum whose only v0.2 variant is
`PositiveRequirementsV1` (canonical identity `positive-requirements.v1`): match
the input contract, derive guarantees from the basis, then apply the existing
truth table as a positive conjunction. It is not an operator-provided rule ID,
callback, or extension hook; new rule semantics require a versioned contract
change.

### 2.3 Lease types

Internal `SourceLease` and `PresentationLease` are opaque request-vault handles
and deliberately do not implement serialization. Stored source material is:

```text
url
headers: bounded allowlisted header pairs
expires_at / stable-lifetime evidence
auth_scope_digest
source_origin
allowed_effects: source-scoped non-authorizing ceiling
```

The Resolve-issued `SourceLease` is audience-neutral and carries no recipient
or granted invocation authority. Its allowed-effects value is only a
source-scoped ceiling. After selection, Registry derives an opaque,
unforgeable `InvocationGrant` containing the exact implementation ID/revision,
exact RPC origin or builtin entrypoint, pinned registry/availability
generations, and granted effects. `LeaseMaterializer` combines a source lease
with that grant and verifies deadline, expiry, auth scope, generations, effects,
source/resource origin policy, and TLS. A builtin receives only the view scoped
to its exact entrypoint. Only the private RPC DTO serializes the existing exact
origin in `allowed_recipient`; the request identity and grant pin the remaining
audience. RPC source fetch policy must not forward headers to a changed origin;
redirects are disabled by default, and any explicitly allowed same-origin
redirect is revalidated. A source requiring headers is not direct-deliverable.
Render never receives source material. Public and RPC wire fixtures are
unchanged by the lease/grant split.

### 2.4 Request context and delivery

`RequestContext` contains a bounded correlation token, request-local random
idempotency seed, absolute deadline, cancellation token, auth-scope digest,
effect grants, and pinned registry/availability generations. Public callers do
not supply idempotency in v0.2.0.

`DeliveryRequirements@1` is selected by the route (`metadata_json` or
`temporary_redirect`). `Delivery@1` contains only public metadata or a
validated headerless redirect locator.

## 3. Port and error contracts

```text
Resolve@1(ResourceRef, RequestContext) -> MediaAsset
Present@1(MediaAsset, PresentationRequirements, RequestContext) -> PresentationRef
Render@1(PresentationRef, DeliveryRequirements, RequestContext) -> Delivery
```

Each async port declares required effects. Render has no network, compute, or
secret effect. Shared `PortError` variants are:

- `InvalidInput`
- `NotFound`
- `NoMatchingImplementation`
- `RequirementsUnsatisfied`
- `Expired`
- `UnauthorizedUpstream`
- `EffectDenied`
- `Overloaded`
- `Unavailable`
- `UpstreamFailure`
- `DeadlineExceeded`
- `ContractViolation`
- `Misconfigured`

Errors carry a stable kind and safe detail plus private source diagnostics.
Private causes, locators, and upstream bodies never cross the API boundary.

## 4. Trust and registry model

### 4.1 Capability definitions

A definition is shipped by Core or loaded from an operator trust store. It has
trusted Core-release or authenticated operator trust-store provenance and a
canonical content digest over all stored semantic fields: provenance,
namespaced contract ID/major, port, input/output/requirements/guarantees schema
fingerprints, the closed entailment-rule variant, effect/error contract, and
conformance suite ID/digest. The contract major and schema fingerprints bind
the compiled closed-type semantics rather than relying on a mutable sidecar.
Deployment config cannot define or edit it.

### 4.2 Implementation descriptors and conformance records

A descriptor is port-specific:

- Resolve: accepted resource policy and produced asset/evidence shape;
- Present: a closed input-contract instance, guarantee basis, and produced
  guarantees;
- Render: accepted presentation caps and delivery kinds.

It binds implementation ID, revision, artifact digest, port/contract
fingerprints, the exact capability-definition content digest, closed input
contract, guarantee basis, executable entailment rule, required effects,
hosting compatibility, and an expected conformance-record digest. A record is
signed or explicitly allowlisted by the operator trust store and binds all
those values, including the full semantic-definition digest, to a suite run. It
is not received from the running service.

### 4.3 Deployment bindings and presets

A binding references a trusted descriptor and supplies only enablement,
revision pin, builtin/RPC invocation, endpoint, `secret_ref`, effect/origin
grants, admission/retry/circuit limits, and deterministic order.

A named preset is separate deployment policy: it selects requirements and an
ordered allowlist of trusted implementation IDs. `default_play_preset` names
one preset. Neither binding nor preset can manufacture guarantees.

### 4.4 Snapshot, handshake, and selection

Startup normalizes definitions, descriptors, records, bindings, and presets and
hashes them into `registry_generation`. The snapshot is immutable; v0.2.0 has
no hot reload. It validates unique IDs, definition provenance and recomputed
content digests, exact descriptor/record binding to those full semantic
definitions, fingerprints, artifact/record digests, effect/origin grants,
secret references, bounds, and preset viability.

Runtime handshake only returns service identity, revision, artifact digest,
port/fingerprint, and conformance-record digest. Every value must exactly match
the trusted local descriptor/record; mismatch is readiness failure. Returned
guarantees, if present, are informational and cannot strengthen the descriptor.

Availability/circuit state has a separate monotonic generation. Selection pins
both generations, filters unavailable candidates, performs generic entailment,
and sorts by preset order then stable ID/revision. Every rejection has a typed
reason. Once sealed, no retry switches implementation or weakens requirements.
`ContractViolation` quarantines the revision until restart/operator action and
increments availability generation.

The sealed selection also causes Registry to derive the unforgeable,
request-scoped `InvocationGrant`; deployments and Resolve implementations
cannot construct one. The grant binds the selected implementation/revision,
exact RPC origin or builtin entrypoint, both pinned generations, and the
allowed effects used by materialization.

## 5. Initial implementations

### 5.1 Dedicated yt-dlp HTTP Resolver

The binding has a wrapper origin/action path, secret reference, exact allowed
resource hosts, and response bounds. YouTube resolution uses an explicit
best-video + best-audio format request. Wrapper request/response structs are
private and deny unknown security-sensitive fields. Numeric nonzero
`exit_code` is rejected before stdout mapping; stderr is bounded to one safe
line.

The Resolver validates unique formats and stream descriptions. Missing,
duplicate, or ambiguous audio/video is a contract error. It may also represent
a proven single upstream source containing both stream types. In either case it
emits representations, caps/evidence, and vault leases; Core never sees yt-dlp
array positions or a JSONPath DSL.

### 5.2 Direct Present and Render

Direct Present uses an exactly-one-representation `PresentInputContract` that
marks `headerless` and `direct_delivery` as required. Its
`PreserveSoleSource` basis emits no guarantee stronger than the source evidence;
the generic requirement check rejects unknown lifetime even when the requested
minimum is zero. The same origin-policy checks apply. It returns the same URL as
a presentation lease and does not call RPC.

Render JSON exposes URL/media type/expiry/guarantees. Redirect Render accepts
only a headerless allowed HTTP(S) presentation origin and creates 307 plus
`Cache-Control: no-store, private`.

### 5.3 RPC HLS Present

The HLS descriptor's closed input contract may accept a single A/V
representation or separate audio/video representations, with guarantees based
on `Conformance`. The implementation materializes all selected leases only by
combining them with the Registry-issued grant for the pinned TLS RPC origin and
performs one HTTP attempt. It never owns retry/backoff/circuit decisions.

A test-only builtin adapter and the RPC adapter use separate artifact-bound
trusted descriptors/conformance records while implementing the same capability
definition, fingerprints, requirements/guarantees, and suite. Rebinding changes
descriptor plus binding but not resolver/API/definition. This proves hosting
neutrality without claiming Direct and HLS are the same capability.

## 6. Present RPC v2 wire contract

C1 freezes JSON Schemas with `additionalProperties: false`, all string/array /
object bounds, and these routes:

- `GET {base}/v2/present/handshake`
- `POST {base}/v2/present`

Handshake success:

```json
{
  "protocol": "present-rpc/2",
  "port": "media.present/1",
  "schema_fingerprint": "sha256:...",
  "implementation_id": "...",
  "implementation_revision": "...",
  "artifact_digest": "sha256:...",
  "conformance_record_digest": "sha256:..."
}
```

Execution uses `Content-Type: application/json`, `Idempotency-Key`, and an
absolute `deadline_unix_ms`. The body contains the same protocol/fingerprint /
implementation identity, request ID, deadline, requirements, and a bounded
private list of source representations with URL, permitted headers, streams,
caps, expiry, auth-scope digest, and audience. Internal lease handles are never
serialized.

The frozen execution field shape is:

```json
{
  "protocol": "present-rpc/2",
  "schema_fingerprint": "sha256:...",
  "implementation_id": "presenter.example.hls",
  "implementation_revision": "2.0.0+digest",
  "request_id": "request-local-correlation",
  "deadline_unix_ms": 1787356800000,
  "asset": {
    "resolution_id": "request-scoped-id",
    "revision": "sha256:...",
    "auth_scope_digest": "sha256:...",
    "representations": [{
      "id": "video",
      "source": {
        "url": "https://source.example/video",
        "headers": {"User-Agent": "bounded-value"},
        "source_origin": "https://source.example",
        "allowed_recipient": "https://presenter.example"
      },
      "media_type": "video/mp4",
      "streams": [{"type": "video", "codec": "avc1.640028"}],
      "capabilities": {
        "duration": "finite",
        "random_access": "supported",
        "reconnect": "supported",
        "direct_delivery": "unsupported",
        "stable_lifetime": {"until": "2026-08-21T20:00:00Z"}
      },
      "evidence_digest": "sha256:..."
    }]
  },
  "requirements": {
    "accepted_media_types": ["application/vnd.apple.mpegurl"],
    "finite": "required",
    "random_access": "required",
    "reconnect": "required",
    "minimum_lifetime_seconds": 3600
  }
}
```

The idempotency key is:

```text
SHA-256(request-local seed, registry generation, capability fingerprint,
        implementation ID/revision, asset resolution digest, auth scope digest,
        requirements digest, canonical body digest)
```

It is stable only for retries of one logical request. Canonical bytes use RFC
8785 JSON canonicalization; retries reuse the exact stored byte buffer.

Success is exactly:

```json
{
  "protocol": "present-rpc/2",
  "presentation": {
    "url": "https://playback.example/session/master.m3u8",
    "media_type": "application/vnd.apple.mpegurl",
    "expires_at": "2026-08-21T20:00:00Z",
    "guarantees": {
      "finite": true,
      "random_access": true,
      "reconnect": true,
      "stable_lifetime": {"until": "2026-08-21T20:00:00Z"}
    }
  }
}
```

An unbounded presentation uses `expires_at: null` and
`stable_lifetime: "unbounded"`; these two fields must agree. Nested guarantees
never repeat `media_type`; the sibling `media_type` is canonical in internal,
RPC, and public fixtures.

Error is exactly a bounded
`{ "protocol":"present-rpc/2", "code":"<wire-code>" }` object. Retryability is
derived only from this local exhaustive table; the remote cannot self-assert it:

| HTTP | Required wire code | Local class | Retry |
| ---: | --- | --- | --- |
| 400 | `invalid_request` | contract violation | no, quarantine |
| 401 | `unauthorized` | upstream unauthorized | no |
| 403 | `forbidden` | upstream unauthorized/effect denied | no |
| 409 | `idempotency_conflict` | contract violation | no, quarantine |
| 422 | `requirements_unsatisfied` | requirements unsatisfied | no |
| 429 | `overloaded` | unavailable | yes if budget remains |
| 500 | `internal_error` | upstream failure | no |
| 502 | `upstream_failure` | upstream failure | yes if budget remains |
| 503 | `unavailable` | unavailable | yes if budget remains |
| 504 | `deadline_exceeded` | deadline/availability | yes if total deadline remains |

Any unlisted status, code/status mismatch, malformed/oversized error, or 2xx
contract mismatch becomes non-retryable `ContractViolation` and quarantines the
revision. Core also validates success schema, allowed playback origin,
descriptor entailment, and remaining lifetime. Bodies are never returned or
logged. Redirect following is disabled for handshake and execution.

## 7. Configuration, bounds, and readiness

One versioned deployment file is selected by `--config` or
`STREAM_PRISM_CONFIG`. Inline secret values are forbidden; v0.2 supports
`env://NAME` references. Server startup and `stream-prism validate --config`
share the same loader, semantic validation, secret resolution, handshake, and
snapshot builder.

Frozen initial bounds (config may choose values inside them):

| Value | Range | Default |
| --- | ---: | ---: |
| total deadline | 100 ms–300 s | 30 s |
| attempts | 1–5 | 3 |
| global inflight | 1–4096 | 128 |
| implementation inflight | 1–1024 | 16 |
| implementation queue | 0–4096 | 64 |
| retry base / max delay | 10 ms–2 s / <=5 s | 100 ms / 1 s |
| Retry-After cap | 0–5 s | 2 s |
| circuit failure threshold | 1–100 | 5 |
| circuit open duration | 1–300 s | 30 s |
| resource/presentation URL | <=8192 bytes | n/a |
| representation / stream count | <=16 / <=16 each | n/a |
| header count / total bytes | <=32 / <=32 KiB | n/a |
| wrapper response / materialized RPC request / RPC response | <=2 MiB / <=2 MiB / <=256 KiB | n/a |
| minimum requested lifetime | 0–604800 s | 0 |

Relationships are validated: implementation inflight cannot exceed global;
retry delay cannot exceed total deadline; every preset has candidates; all
origins are HTTPS except explicitly allowed loopback test bindings.

Circuit state is Closed -> Open after the configured consecutive retryable
availability failures -> HalfOpen after cooldown with exactly one probe ->
Closed on success or Open on failure. Deterministic 4xx/schema/guarantee errors
do not increment availability failure counts; a contract violation quarantines
immediately.

`/health/live` only proves event-loop service. `/health/ready` returns a generic
safe status/code and is true only when a valid snapshot exists and every public
preset has viable implementations after required handshakes/availability.
Exact config paths and causes appear only in validate stderr/operator logs.

Prometheus `/metrics` freezes these series:

| Name | Type/unit | Labels |
| --- | --- | --- |
| `stream_prism_requests_total` | counter | `port,implementation,outcome` |
| `stream_prism_request_duration_seconds` | histogram/seconds | `port,implementation,outcome` |
| `stream_prism_retries_total` | counter | `port,implementation,reason` |
| `stream_prism_overload_total` | counter | `scope,implementation` |
| `stream_prism_contract_violations_total` | counter | `port,implementation` |
| `stream_prism_inflight` | gauge | `scope,implementation` |
| `stream_prism_queue_depth` | gauge | `implementation` |
| `stream_prism_circuit_state` | one-hot gauge | `implementation,state` |
| `stream_prism_quarantined` | gauge | `implementation` |

Allowed label values come only from trusted bounded registry data and stable
enums. URL, host, query, request/correlation ID, auth scope, header, body, and
secret are forbidden labels. Scrape tests trigger each path, assert counter /
histogram increments, inflight/queue return to zero, circuit one-hot transitions
Closed/Open/HalfOpen, quarantine becomes one, and forbidden sentinels are absent.

## 8. Admission, deadline, and retry

A single coordinator owns global capacity and per-implementation inflight/FIFO.
On admission it atomically acquires both execution counters or, if that
implementation has queue room, stores one bounded queue ticket without holding
either execution permit. Cancellation/deadline/drop removes the ticket.
Wake-up atomically rechecks both counters; another implementation can proceed
whenever global capacity exists. No queued-request worker task is spawned.

The absolute deadline covers queueing, each transport attempt, backoff, and
response validation. Each transport invocation performs exactly one I/O
attempt. A failed attempt may attach the private typed
`TransportAttemptObservation::Disconnect` or
`TransportAttemptObservation::HttpStatus { status, retry_after }` to its typed
error; `retry_after` is a bounded optional numeric delta. Adapters classify
success, malformed/oversized responses, authorization, local failures, and
deadline/cancellation through their normal typed result/error contract and
private diagnostics. They never retry, sleep, update circuit/quarantine state,
or project a public error. The service alone maps the observation and error
through the exhaustive contract table and retries only disconnect and
429/502/503/504, bounded by attempts and remaining time, with the exact selected
revision/body/key. It honors numeric `Retry-After` only within the cap. 401/403,
bad schema/locator/guarantee, expiry, and effect denial are not retried.

Queue/full-capacity returns safe 503 in v0.2.0; there is no tenant identity and
therefore no fabricated tenant 429. Upstream 429 remains an internal retryable
classification.

## 9. Public HTTP surface

### 9.1 Request and response

```json
{
  "resource": {"url": "https://www.youtube.com/watch?v=..."},
  "preset": "media-server"
}
```

`preset` is optional and uses the default. Instead, callers may supply:

```json
{
  "resource": {"url": "https://www.youtube.com/watch?v=..."},
  "requirements": {
    "accepted_media_types": ["application/vnd.apple.mpegurl"],
    "finite": "required",
    "random_access": "required",
    "reconnect": "required",
    "minimum_lifetime_seconds": 3600
  }
}
```

Preset and requirements are mutually exclusive; unknown fields are rejected.
Success has `url`, `media_type`, `expires_at` (timestamp or null only for proven
unbounded), and the same shaped guarantees.

`GET /v2/play/{scheme}/{authority}/{path...}?raw-query` retains escaped path /
query preservation and uses the default preset. Only HTTP(S), valid authority,
approved resource hosts, and valid percent encoding are accepted.

### 9.2 Exhaustive problem mapping

| Port/config condition | HTTP | Stable code |
| --- | ---: | --- |
| invalid input / bad target | 400 | `invalid_request` |
| no matching resolver/resource | 404 | `resource_not_supported` |
| requirements/no implementation/expired | 422 | `requirements_unsatisfied` |
| upstream 401/403 | 502 | `upstream_unauthorized` |
| upstream/deterministic transport failure | 502 | `upstream_failure` |
| contract violation | 502 | `implementation_contract_violation` |
| queue/capacity/circuit unavailable | 503 | `temporarily_unavailable` |
| total deadline exhausted | 504 | `deadline_exceeded` |
| effect denied / misconfigured runtime state | 503 | `deployment_not_ready` |

All use `application/problem+json` with stable `type`, `title`, `status`, `code`,
and optional safe detail/request correlation. No upstream body, URL, header,
locator, implementation endpoint, or config path is exposed.

## 10. Migration and deletion

Cut over once. Delete all `/v1/*`, feed routes, formatters, feed models,
universal mappings, provider manifests/schemas/YAML, processor v1, debug example,
`rss`/`serde_json_path` and other dead dependencies, `PROVIDERS_DIR`, and old
Docker volume wiring. Unknown old config keys fail validation. Specs and README
are updated so searches do not describe a live v1 contract.

## 11. Conformance and release

The repository includes an integration-only reference Present v2 service/harness
outside Core. GitHub preflight is two-stage to avoid circular trust:

1. Build the presenter, calculate its artifact digest, run the real split-A/V
   data-plane suite directly with ffmpeg/equivalent, and emit an explicit
   allowlisted conformance record plus suite report bound to artifact digest,
   implementation revision, fingerprints, suite digest, and candidate SHA.
2. Configure Core with that exact record, require handshake/readiness match, and
   exercise the end-to-end Resolve/Present/Render flow twice.

The suite verifies playlist type/ENDLIST, content types, GET+HEAD, segments near
middle/end, disconnect/reconnect, expiry/lifetime, and the Core's 307. Artifact,
record, and report digests are retained as workflow evidence. This is a hard
pre-tag gate; Emby/Kodi remains post-release manual scope.

Preflight first runs on an immutable unique `release-candidate/v0.2.0-N` ref and
also builds/dry-runs five targets. A failed candidate is never force-updated;
fixups are autosquashed locally and a new `N` is pushed. Only a green candidate
fast-forwards main, whose gates are confirmed again. Release workflow verifies
the tag is on remote main, builds or retrieves the same artifacts, creates a
draft release with changelog, uploads
four target-named Unix tarballs plus one Windows zip and SHA256 checksums,
verifies all ten files, then publishes. Docker raw ref-name produces `v0.2.0`
and `latest` multi-arch indexes for amd64+arm64.

Before each candidate push, record pre-C1 SHA, create fixups with
`git commit --fixup=<sha>`, then run
`GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash <pre-C1>`. Fetch origin and
require no divergence; never force-push. If a main-only failure escapes the
identical candidate gates, add a forward owning fix and rerun rather than
rewriting main. After tag publication,
transient jobs rerun on the same SHA and substantive defects release v0.2.1.
