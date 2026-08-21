# StreamPrism Capability Architecture RFC

- Status: accepted for StreamPrism v0.2.0
- Contract line: `media-control/1`
- Public API line: `/v2`
- Present RPC line: `present-rpc/2`
- Replaces: Provider manifests, universal response mapping, `OutputProfile`,
  direct/composite branching, and Media Processor Protocol v1

This RFC is the normative C1 contract for v0.2.0. JSON wire shapes are
normatively defined by the schemas in [`../schemas/v2`](../schemas/v2); this
document defines the domain, trust, lifecycle, selection, operational, and
release rules that JSON Schema cannot express.

## 1. Scope and invariants

StreamPrism Core is a stateless media control plane. It passes descriptions and
request-scoped locator leases; it never proxies media bytes, accepts public
ffmpeg arguments, or owns presenter storage.

The only v0.2 playback composition is:

```text
Render@1(Present@1(Resolve@1(resource), presentation requirements),
         delivery requirements)
```

This fixed pipeline is not a user-authored DAG. RSS, M3U, feed/item, Catalog,
DASH, LL-HLS, a universal HTTP/JSON mapping language, WASI hosting, native DSO
loading, and a Core-side processor-v1 adapter are outside v0.2.0.

Capability meaning is independent of hosting. v0.2.0 supports builtin and RPC
implementations. A native implementation shipped in Core shares the Core trust
and release boundary; untrusted native dynamic libraries are forbidden.

## 2. Stable contracts

There are four stable intermediate representations. Requirements and request
context are typed port inputs, not additional media IRs.

### 2.1 `ResourceRef@1`

| Field | Contract |
| --- | --- |
| `url` | Validated HTTP(S) resource identity, at most 8192 UTF-8 bytes |

Before Resolve, Core rejects userinfo, IP literals, invalid ports or percent
encoding, and hosts not allowed by the selected Resolver binding. Escaped path
and raw query are preserved. A resource URL is sensitive and must not be logged
or used as a metric label.

### 2.2 `MediaAsset@1`

| Field | Contract |
| --- | --- |
| `asset_id` | Bounded request-scoped opaque resolution identity |
| `revision` | Optional resolver evidence digest; never a cross-request cache key |
| `auth_scope_digest` | Non-secret digest of the authorization scope |
| `representations` | One to 16 source representations |

Each representation has a bounded unique ID, an opaque `SourceLease`, an
optional standard media type, one to 16 typed streams, source capabilities, and
trusted capability evidence. A stream has `type: audio | video` and an optional
bounded codec string. One representation may contain both audio and video, or
different representations may carry them. There is no `muxed` kind, positional
source meaning, or direct/composite asset classification.

Source capabilities are:

| Capability | Values |
| --- | --- |
| duration | `unknown`, `finite`, `open` |
| random access | `unknown`, `supported`, `unsupported` |
| reconnect | `unknown`, `supported`, `unsupported` |
| direct delivery | `unknown`, `supported`, `unsupported` |
| stable lifetime | `unknown`, `until(timestamp)`, `unbounded` |

Capability evidence contains the trusted issuer implementation ID and revision,
one method from `trusted_fixture`, `wrapper_contract`, `probe`, or
`signed_metadata`, and a SHA-256 digest. Evidence is provenance, not a
self-authorizing runtime claim.

### 2.3 `PresentationRef@1`

| Field | Contract |
| --- | --- |
| `locator` | Opaque, non-serializable `PresentationLease` handle |
| `media_type` | Standard MIME type proved by the selected capability |
| `guarantees` | Finite, random-access, reconnect, and stable-lifetime facts |
| `expires_at` | RFC 3339 timestamp, or `null` only for proved unbounded lifetime |

`guarantees.stable_lifetime` is either `until(timestamp)` or `unbounded`.
Unknown is not a valid presentation guarantee. For a bounded result,
`expires_at` and the `until` timestamp are identical. For an unbounded result,
`expires_at` is `null` and stable lifetime is `unbounded`.

### 2.4 `Delivery@1`

Delivery is the API-boundary projection of a presentation. It is exactly one of:

- `metadata_json`: public URL, media type, expiry, and guarantees; or
- `temporary_redirect`: a validated headerless HTTP(S) locator, status 307, and
  `Cache-Control: no-store, private`.

Delivery never contains a source lease, source headers, implementation
endpoint, secret, upstream body, or private diagnostic.

### 2.5 Typed port inputs

`PresentationRequirements@1` contains:

- one to 16 unique accepted media types;
- `finite`, `random_access`, and `reconnect`, each `any | required`; and
- `minimum_lifetime_seconds`, from 0 through 604800.

Requirements are positive one-sided constraints. `any` means that the caller
does not constrain that property; it never means false. `required` can be
satisfied only by a proved positive guarantee.

`DeliveryRequirements@1` is selected by the route and is exactly
`metadata_json` or `temporary_redirect`.

`RequestContext@1` carries a bounded correlation token, request-local random
idempotency seed, cancellation, one absolute deadline, an auth-scope digest,
effect grants, and pinned registry and availability generations. Public callers
cannot provide the idempotency seed or generation pins.

## 3. Fixed ports and effects

```text
Resolve@1(ResourceRef@1, RequestContext@1) -> MediaAsset@1
Present@1(MediaAsset@1, PresentationRequirements@1, RequestContext@1)
  -> PresentationRef@1
Render@1(PresentationRef@1, DeliveryRequirements@1, RequestContext@1)
  -> Delivery@1
```

Resolve and Present declare their required network, compute, storage, and
secret effects. A binding grants a subset; an invocation is rejected when the
required set is not granted. Render has no network, compute, storage, or secret
effect and must not fetch media.

All ports observe the same cancellation token and absolute deadline. They use
the shared error taxonomy in section 9. A transport performs exactly one
attempt; a failed attempt may attach the private typed
`TransportAttemptObservation` to its `PortError`. The closed retry-relevant
variants are `Disconnect` and `HttpStatus { status, retry_after }`, where
`retry_after` is an optional bounded numeric delta. The adapter parses and
validates its bounded protocol response and classifies all other outcomes into
the typed error taxonomy and private diagnostics. It does not retry, sleep,
update operational state, or decide public error semantics. The pipeline
service alone interprets the observation and owns queueing, retry, backoff,
circuit, quarantine, and final public error projection. Observation data and
private diagnostics are never exposed or logged.

## 4. Requirement entailment

### 4.1 Closed Present contracts

Every Present descriptor contains one `PresentInputContract@1`. It is a closed
typed value with only these axes:

- a bounded inclusive representation-count range;
- a non-empty required aggregate stream-kind set drawn from `audio` and `video`;
- closed per-source requirements for `finite`, `random_access`, `reconnect`,
  `direct_delivery`, and `headerless`, each `any | required`, plus stable
  lifetime as `any | at_least_seconds(N)`.

The aggregate stream kinds must be present somewhere in the asset. Every
per-source field marked `required`, and every stable-lifetime minimum, must be
proved for every representation passed to that invocation. Missing, false,
unsupported, expired, or unknown facts do not satisfy a positive requirement.
The contract cannot contain implementation IDs, capability-ID switches,
arbitrary predicates, expressions, or a configuration DSL. A future new input
axis requires a new version of this trusted type.

Its executable shape is therefore equivalent to:

```text
PresentInputContract@1 {
  representation_count: InclusiveRange,
  aggregate_required_streams: Set<audio | video>,
  source_facts: {
    finite, random_access, reconnect, direct_delivery, headerless: any | required,
    stable_lifetime: any | at_least_seconds(N)
  }
}
```

The representation range and lifetime value are bounded by the MediaAsset and
public lifetime limits; the stream set rejects duplicate or unknown members.

Every Present descriptor also declares one `PresentGuaranteeBasis@1`:

- `Conformance`: candidate guarantees are the fixed guarantees certified by
  the descriptor and conformance record for the bound capability definition;
  or
- `PreserveSoleSource`: applicable only when the input contract admits exactly
  one representation, and candidate guarantees are no stronger than the
  positive media type, duration, random-access, reconnect, and lifetime facts
  proved for that sole source.

Both bases produce the same typed candidate-guarantee value. Registry selection
then applies the single entailment table below; it does not branch on an
implementation ID, capability ID, or hosting kind. `PreserveSoleSource` is the
typed Direct rule, not a privileged Core shortcut. `Conformance` cannot import
runtime self-assertions or guarantees absent from the trusted definition,
descriptor, and conformance record.

`EntailmentRule` is a closed executable enum with the sole v0.2 variant
`PositiveRequirementsV1` (canonical identity `positive-requirements.v1`). Core
executes that variant as a positive conjunction: match the input contract,
derive candidate guarantees from the selected guarantee basis, and require
every row applicable to the request in section 4.2 to entail. It is not an
operator-provided string, callback, capability-specific dispatch key, or
extension hook. New entailment semantics require a versioned contract change.

### 4.2 Uniform entailment

Unknown evidence never entails a positive requirement. Selection and
post-execution validation use the following table:

| Requirement | Candidate/result fact | Entails? |
| --- | --- | --- |
| accepted media types | produced media type is an exact normalized member | yes |
| accepted media types | missing or outside the set | no |
| finite = `any` | any duration state at candidate selection | yes |
| finite = `required` | finite is proved | yes |
| finite = `required` | open, false, or unknown | no |
| random access = `any` | any source/candidate state | yes |
| random access = `required` | supported/true is proved | yes |
| random access = `required` | unsupported/false/unknown | no |
| reconnect = `any` | any source/candidate state | yes |
| reconnect = `required` | supported/true is proved | yes |
| reconnect = `required` | unsupported/false/unknown | no |
| minimum lifetime = `N` | unbounded, or `until - now >= N` | yes |
| minimum lifetime = `N` | unknown, expired, or remaining lifetime `< N` | no |

`minimum_lifetime_seconds: 0` does not turn unknown lifetime into unbounded.
Every successful `PresentationRef` still proves either an exact bounded expiry
or unbounded lifetime. Entailment is evaluated at selection and again after
execution using the then-current time.

Direct Present's `PresentInputContract` requires exactly one representation and
marks `headerless` and `direct_delivery` as required; playback-origin policy is
separately enforced. Its `PreserveSoleSource` basis may expose only the source
facts that are proved. The uniform requirement check rejects unknown lifetime,
including when the requested minimum is zero. These are typed descriptor and
policy rules, not new public requirements or a special selection branch.

`media.presentation.hls.vod@1` guarantees the HLS media type, finite duration,
random access, reconnect, and stable independently retrievable segments for the
declared lifetime. MIME alone does not prove this capability.

## 5. Trust and registry direction

The following concerns are separately versioned and cannot strengthen one
another:

1. A **capability definition** is shipped by Core or loaded from an operator
   trust store. It carries trusted provenance and a canonical content digest
   over the canonical serialization of its full semantic definition:
   namespaced contract ID/major, canonical input and output schema fingerprints,
   requirements/guarantees schema fingerprints, the closed entailment-rule
   variant, effects/errors, and conformance suite ID/digest. Every stored
   semantic field is included; the contract major and schema fingerprints bind
   the compiled closed-type semantics rather than relying on a mutable sidecar.
   Provenance identifies the supplying Core release or authenticated operator
   trust-store entry.
2. An **implementation descriptor** binds an implementation ID, revision,
   artifact digest, port and schema fingerprints, the exact capability-
   definition content digest, its closed input contract and guarantee basis,
   produced guarantees, required effects, allowed hosting kinds, and expected
   conformance-record digest.
3. A trusted **conformance record** is signed or explicitly allowlisted by the
   operator. It binds the descriptor fields, the full capability-definition
   content digest, and suite result to the tested artifact. It never comes from
   the running implementation.
4. A **deployment binding** can only enable and pin a trusted descriptor. It
   supplies builtin/RPC invocation, endpoint, secret/effect/origin grants,
   admission/retry/circuit limits, and deterministic order.
5. A named **preset** contains requirements and an ordered allowlist of trusted
   implementation IDs. `default_play_preset` names one preset.

A binding, preset, or handshake cannot define capabilities, edit guarantees, or
mint conformance. The RPC handshake only proves that the running identity,
revision, artifact digest, port/fingerprint, and record digest exactly equal the
trusted local descriptor and record.

Startup validates and normalizes all trusted inputs into one immutable registry
snapshot. Its canonical digest is `registry_generation`; v0.2.0 has no hot
reload. Validation authenticates definition provenance, recomputes each
definition content digest, and requires every descriptor and conformance record
to bind that exact full semantic definition. Availability has a separate
monotonic generation.

After Resolve provides observed representations, selection:

1. pins both generations;
2. enumerates only the preset's allowlisted descriptors;
3. rejects trust, contract, hosting, effect, cap, entailment, expiry, and current
   availability mismatches with typed reasons;
4. orders survivors by preset order, then stable implementation ID and revision;
5. seals one implementation ID, revision, descriptor, requirements, and
   generations for the logical request; and
6. derives an opaque, unforgeable, request-scoped invocation grant for that
   selection, binding the implementation ID/revision, exact RPC origin or
   builtin entrypoint, pinned registry/availability generations, and the
   granted effects.

The v0.2 explain record uses only these bounded rejection codes:

| Code | Meaning |
| --- | --- |
| `trust_mismatch` | descriptor/record/artifact trust does not match |
| `contract_mismatch` | port, major, schema fingerprint, or definition content digest does not match |
| `hosting_unsupported` | descriptor cannot use the configured hosting kind |
| `effect_denied` | binding grants do not cover required effects |
| `input_caps_unsupported` | observed representations do not match the closed input contract |
| `media_type_unsatisfied` | no produced media type is accepted |
| `finite_unsatisfied` | finite duration is required but not proved |
| `random_access_unsatisfied` | random access is required but not proved |
| `reconnect_unsatisfied` | reconnect is required but not proved |
| `lifetime_unsatisfied` | stable lifetime is unknown or too short |
| `expired` | required source evidence or lease has expired |
| `unavailable` | current health/circuit state excludes the candidate |
| `quarantined` | the exact implementation revision is quarantined |

The selected record uses `preset_order` and, when necessary,
`stable_id_revision_tiebreak` as its bounded selection reason. Startup-invalid
trust, bindings, and presets make the deployment not ready; they are never
silently ignored to manufacture a smaller registry.

Health may remove a candidate before selection. After selection, retry never
changes implementation, revision, capability, requirements, or generations and
never silently falls back to Direct or another implementation. Explain output
may expose typed rejection reasons to operators; public responses do not.

## 6. Evidence and lease security

`SourceLease` and `PresentationLease` are opaque request-vault handles and do
not implement serialization. A Resolve-issued `SourceLease` is audience-neutral:
vault source material contains a URL, bounded allowlisted headers, expiry and
stable-lifetime evidence, auth-scope digest, source origin, and an allowed-effect
ceiling, but no recipient or granted invocation authority. The ceiling
constrains later use and does not itself authorize an invocation. Resolve
therefore cannot pre-authorize a presenter that has not yet been selected.

After deterministic selection, Registry derives the opaque, unforgeable
invocation grant described in section 5. `LeaseMaterializer` requires both the
source lease and that grant. It verifies cancellation/deadline, expiry, auth
scope, the grant's pinned generations and effects, resource/source-origin
policy, TLS, and the exact RPC origin or builtin entrypoint before producing a
recipient-scoped view. A builtin receives only the view authorized for its
exact entrypoint. Only the private RPC wire DTO serializes an audience: its
existing `allowed_recipient` field contains the exact RPC origin, while the
request identity fields and grant pin the implementation and revision. No
public or Present RPC wire shape changes are introduced by this split.

Effect grants are authorization inputs to materialization and are deliberately
not serialized as remote-controlled authority. The Present RPC contract grants
only the source-fetch operation represented by the materialized DTO.

Source redirects are disabled by default. An explicitly allowed same-origin
redirect is revalidated; headers are never forwarded to a changed origin. A
source requiring headers is not directly deliverable. Playback redirects are
headerless and must match the binding's playback-origin allowlist. Source and
playback URLs, query strings, headers, credentials, bodies, lease material, and
secret values are absent from public errors, logs, traces, and metric labels.

Bindings may admit provider-controlled dynamic source hosts through an explicit
DNS suffix rule. Such a rule matches only the suffix itself or a subdomain on a
label boundary (for example, `googlevideo.com` and `*.googlevideo.com`, never
`notgooglevideo.com`), and it authorizes only HTTPS on effective port 443. The
lease still records and later revalidates the exact observed origin; a suffix
rule is not authority to change scheme, port, or origin after issuance.

## 7. Public HTTP v2

### 7.1 Routes

- `POST /v2/present` consumes and returns JSON defined by
  `public-present-request.schema.json` and
  `public-present-response.schema.json`.
- `GET /v2/play/{scheme}/{authority}/{path...}?{raw-query}` reconstructs the
  target without normalizing its escaped tail or query, uses the configured
  default play preset, and renders a safe 307 redirect.

`POST /v2/present` accepts `resource.url` plus either a named `preset`, inline
`requirements`, or neither. Preset and inline requirements are mutually
exclusive; neither means `default_play_preset`. Unknown fields are rejected.
Callers cannot name an implementation, revision, endpoint, plugin, or hosting
kind.

`GET /v2/play` accepts only HTTP(S), valid authority/port/percent encoding, and
an approved resource host. Its success always includes
`Cache-Control: no-store, private`. All `/v1/*`, RSS, and M3U routes are removed
at the v0.2 cutover and have no alias.

### 7.2 RFC 9457 problems

Failures use `application/problem+json`. The schema freezes `type`, `title`,
`status`, and `code`; optional `detail`, `instance`, and `correlation_id` are
bounded safe projections. Private causes never cross the boundary.

| Condition | HTTP | Code |
| --- | ---: | --- |
| invalid input or target | 400 | `invalid_request` |
| no matching resolver/resource | 404 | `resource_not_supported` |
| no implementation, unmet requirements, or expired input | 422 | `requirements_unsatisfied` |
| upstream 401/403 | 502 | `upstream_unauthorized` |
| deterministic upstream/transport failure | 502 | `upstream_failure` |
| implementation contract violation | 502 | `implementation_contract_violation` |
| queue, capacity, circuit, or implementation unavailable | 503 | `temporarily_unavailable` |
| effect denied or invalid runtime deployment state | 503 | `deployment_not_ready` |
| total deadline exhausted | 504 | `deadline_exceeded` |

## 8. Present RPC v2

The v0.2.0 Present RPC wire schema fingerprint is:

```text
sha256:4cd4aec93627442b5fabe3c255ce2e1f7cd9e4c48e9c28627b2e222da8e1e7e7
```

It is SHA-256 over the RFC 8785 canonical JSON array of the parsed
`common`, `present-rpc-request`, `present-rpc-success`, and
`present-rpc-error` schema documents, ordered lexically by `$id`. The handshake
schema, manifest, and fixtures are excluded to avoid self-reference and
non-contract example churn. [`contract-manifest.json`](../schemas/v2/contract-manifest.json)
records the bundle members and raw artifact digests. A handshake or request
with any other fingerprint is incompatible with this release, even if its JSON
happens to validate structurally.

### 8.1 Routes and headers

- `GET {base}/v2/present/handshake`
- `POST {base}/v2/present`

Redirect following is disabled for both. Success and error bodies use
`Content-Type: application/json`; execution requires
`Content-Type: application/json`, `Accept: application/json`, and exactly one
`Idempotency-Key`. Protocol-owned headers cannot be overridden by deployment
configuration.

The key is lowercase `sha256:` plus 64 hexadecimal digits computed over an
unambiguous length-prefixed sequence of:

```text
request-local seed
registry generation
capability/schema fingerprint
implementation ID and revision
asset resolution digest
auth-scope digest
requirements digest
canonical request-body digest
```

The key is stable only for retries of one logical request. JSON request bytes
are RFC 8785 canonicalized once and retained; every retry sends the exact same
byte buffer and key. `deadline_unix_ms` is an absolute Unix epoch millisecond
integer. It must be in the future when dispatched and no later than the one
service deadline, whose configured duration is 100 ms through 300 s.

The execution body follows `present-rpc-request.schema.json`. Internal lease and
invocation-grant handles never appear. The wire `asset.resolution_id` is the
request-scoped projection of `MediaAsset.asset_id`. Each materialized
representation includes only the selected source URL and permitted headers,
exact source and recipient origins, typed streams and caps, and an evidence
digest. Its stable lifetime is the serialized lease expiry fact; the outer
auth-scope digest, request implementation identity, and wire
`allowed_recipient` are projections authorized by the Registry grant and
complete the lease audience.

### 8.2 Handshake and execution results

The handshake follows `present-rpc-handshake.schema.json` and is compared field
for field with trusted local data. No extra runtime guarantee can strengthen
the descriptor.

Execution success follows `present-rpc-success.schema.json`. Core then validates
schema, protocol, allowed playback origin, descriptor entailment, timestamp
agreement, and remaining lifetime before creating a `PresentationLease`.

Execution errors follow `present-rpc-error.schema.json` and are exactly
`protocol` plus `code`. Retryability is derived locally from this exhaustive
status/code table; the remote cannot assert it:

| HTTP | Required code | Local class | Retry |
| ---: | --- | --- | --- |
| 400 | `invalid_request` | contract violation | no; quarantine |
| 401 | `unauthorized` | upstream unauthorized | no |
| 403 | `forbidden` | upstream unauthorized/effect denied | no |
| 409 | `idempotency_conflict` | contract violation | no; quarantine |
| 422 | `requirements_unsatisfied` | requirements unsatisfied | no |
| 429 | `overloaded` | unavailable | yes if attempts/deadline remain |
| 500 | `internal_error` | upstream failure | no |
| 502 | `upstream_failure` | upstream failure | yes if attempts/deadline remain |
| 503 | `unavailable` | unavailable | yes if attempts/deadline remain |
| 504 | `deadline_exceeded` | deadline/availability | yes if total deadline remains |

Any unlisted status, status/code mismatch, malformed or oversized error, or 2xx
contract mismatch is a non-retryable `ContractViolation` and immediately
quarantines the pinned revision. Bodies are never returned or logged.

### 8.3 Wire bounds

All objects reject unknown fields. Schema character limits are an early bound;
the service additionally enforces UTF-8 byte and total encoded-size limits
before allocation or use.

| Value | Bound |
| --- | ---: |
| URL | 8192 UTF-8 bytes |
| representation count | 1–16 |
| streams per representation | 1–16 |
| header count | 0–32 |
| header-name length | 128 ASCII bytes |
| individual header value | 8192 UTF-8 bytes |
| all materialized header names/values | 32 KiB |
| materialized RPC request | 2 MiB |
| handshake/execution response | 256 KiB |
| request/correlation or opaque ID | 128 UTF-8 bytes |
| media type / codec | 127 / 128 UTF-8 bytes |

## 9. Error taxonomy

Every port returns a stable kind, bounded safe detail, and a private diagnostic
cause. The complete shared set is:

| Port error | Meaning | Public projection |
| --- | --- | --- |
| `InvalidInput` | malformed or policy-invalid input | `invalid_request` |
| `NotFound` | resource is unsupported or absent | `resource_not_supported` |
| `NoMatchingImplementation` | no trusted candidate remains | `requirements_unsatisfied` |
| `RequirementsUnsatisfied` | facts do not entail requirements | `requirements_unsatisfied` |
| `Expired` | required source/presentation lease expired | `requirements_unsatisfied` |
| `UnauthorizedUpstream` | upstream rejected authorization | `upstream_unauthorized` |
| `EffectDenied` | binding lacks a required effect | `deployment_not_ready` |
| `Overloaded` | bounded admission rejected the request | `temporarily_unavailable` |
| `Unavailable` | implementation/circuit is unavailable | `temporarily_unavailable` |
| `UpstreamFailure` | deterministic or exhausted upstream failure | `upstream_failure` |
| `DeadlineExceeded` | the absolute total deadline expired | `deadline_exceeded` |
| `ContractViolation` | trusted implementation broke its contract | `implementation_contract_violation` |
| `Misconfigured` | runtime deployment is invalid/not ready | `deployment_not_ready` |

Only retryable availability failures affect the circuit. Invalid input,
authorization, effect, expiry, schema, URL, and guarantee failures are never
retried. Contract violations use quarantine rather than circuit counting.

## 10. Frozen operational bounds

Configuration may choose values only inside these limits:

| Value | Range | Default |
| --- | ---: | ---: |
| total deadline | 100 ms–300 s | 30 s |
| attempts | 1–5 | 3 |
| global inflight | 1–4096 | 128 |
| implementation inflight | 1–1024 | 16 |
| implementation queue | 0–4096 | 64 |
| retry base delay | 10 ms–2 s | 100 ms |
| retry maximum delay | base–5 s | 1 s |
| `Retry-After` cap | 0–5 s | 2 s |
| circuit failure threshold | 1–100 | 5 |
| circuit open duration | 1–300 s | 30 s |
| wrapper response | at most 2 MiB | n/a |
| materialized RPC request | at most 2 MiB | n/a |
| RPC response | at most 256 KiB | n/a |
| minimum requested lifetime | 0–604800 s | 0 |

Implementation inflight cannot exceed global inflight. Retry delays cannot
exceed the total deadline. Every preset must have a viable trusted candidate.
All production origins are HTTPS; explicit loopback HTTP is test-only.

## 11. Admission, retry, circuit, and quarantine

One admission coordinator atomically owns the global execution count and each
implementation's execution count and bounded FIFO. If both permits are
available, it acquires both. Otherwise it stores at most one cancellable ticket
in that implementation's FIFO without holding either execution permit. No
worker task is created per ticket. Drop, cancellation, and deadline remove the
ticket. Wake-up atomically rechecks both counters, so saturation of one
implementation cannot block another while global capacity exists.

Queueing, every transport attempt, validation, and exponential backoff with
bounded jitter consume one absolute deadline. The service retries only
disconnect and RPC 429/502/503/504, at most the configured attempt count, with
the exact sealed revision, generations, canonical bytes, and idempotency key.
Numeric `Retry-After` is honored only within its cap. Local queue/capacity
exhaustion is a safe 503; v0.2 has no fabricated tenant 429.

The circuit state machine is:

```text
Closed -- consecutive retryable failures reach threshold --> Open
Open   -- cooldown elapses; exactly one probe admitted ------> HalfOpen
HalfOpen -- probe succeeds ----------------------------------> Closed
HalfOpen -- probe fails -------------------------------------> Open
```

Non-probe calls are rejected while Open or while the HalfOpen probe is in
flight. A success resets the consecutive-failure count. Deterministic 4xx,
schema/guarantee failures, and caller cancellation do not increment it. A
contract violation immediately quarantines the exact implementation revision,
increments availability generation, removes it from selection, and remains
until restart or explicit operator action; quarantine is not a circuit state.

## 12. Readiness and telemetry

`/health/live` proves only that the process/event loop is serving.
`/health/ready` returns a generic safe status and is true only when a valid
snapshot exists and every public preset has a viable implementation after
required handshakes and availability filtering. Exact paths and causes appear
only in `validate --config` stderr and operator logs.

The v0.2 metrics surface is exactly:

| Metric | Type/unit | Labels |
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

Label values come only from trusted bounded registry IDs and stable enums.
URLs, hosts, query strings, request/correlation IDs, auth scopes, headers,
bodies, locators, tenant-like values, and secrets are forbidden labels. Tests
must assert counter/histogram movement, zero cleanup, circuit one-hot
transitions, quarantine, and sentinel absence from responses, logs, traces, and
labels.

## 13. Conformance and release gates

HLS VOD conformance requires a finite playlist with
`#EXT-X-PLAYLIST-TYPE:VOD` and `#EXT-X-ENDLIST`, correct MIME types, GET and
probe-friendly HEAD, stable independently retrievable init/media segments,
middle/end seeking after disconnect and reconnect, and availability for the
advertised lifetime. A protocol mock, endless stream, or MIME assertion cannot
establish this evidence.

Release preflight is two-stage and cannot be waived:

1. On the exact immutable candidate SHA, build and digest the integration-only
   reference Present v2 service. Run real split-A/V media through ffmpeg or an
   equivalent data plane, then emit an explicitly allowlisted conformance
   record and report bound to artifact digest, revision, schema fingerprints,
   suite digest, and candidate SHA.
2. Configure Core with that exact record, require handshake/readiness equality,
   and run the end-to-end Resolve/Present/Render HLS and 307 flow twice.

Preflight also dry-runs five target-qualified release archives with locked
dependencies. The same SHA must pass CI, Docker, and preflight first on a new
immutable `release-candidate/v0.2.0-N` ref and then on main. Failed candidates
are never rewritten. Main advances only by fast-forward to a green candidate.

Only then may an annotated `v0.2.0` tag be created at remote main. Release is
draft-first and publishes only after four unique Unix tarballs, one Windows zip,
and five matching SHA-256 checksum files are verified. GHCR `v0.2.0` and
`latest` must be amd64+arm64 OCI indexes. Docker Hub is required only when both
credentials are present. A tag is never moved; substantive post-tag defects use
v0.2.1.

## 14. Historical processor-v1 facts retained

Media Processor Protocol v1 is superseded and is not a compatibility boundary.
The following facts informed v2 and remain valid independently of the old
ontology:

- external-service redirects are disabled and protocol headers cannot be
  overridden;
- retries reuse byte-identical bodies and request-local idempotency identity;
- disconnect and 429/502/503/504 are the only retryable transport/status
  classes, within a total budget;
- source/playback URLs, queries, headers, credentials, response bodies, and
  secrets are neither exposed nor logged; and
- real HLS VOD requires VOD/ENDLIST, correct MIME, GET/HEAD, independently
  retrievable stable segments, reconnect, middle/end seek, and lifetime proof.

The v1 `operation: mux`, profile names, source roles, request/response envelopes,
and Core-owned processor configuration are historical only and must not be
implemented by Core v0.2.0.
