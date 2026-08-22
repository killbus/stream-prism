# Error Handling

> Executable v2 error contracts for the fixed Resolve → Present → Render pipeline.

## Scenario: Public v2 API and typed-port failures

### 1. Scope / Trigger

Use this contract when changing public routes, request validation, typed-port
errors, retry/circuit behavior, or startup/readiness validation. StreamPrism is
a control plane: it returns metadata JSON or a header-only redirect and never
proxies media bytes.

The removed `/v1/*`, ProviderManifest, OutputProfile, processor-v1, RSS, and M3U
models are not compatibility surfaces. Do not map new failures back to those
types or routes.

### 2. Signatures

- Metadata: `POST /v2/present`
- Playback: `GET /v2/play/{scheme}/{authority}/{path...}?{raw_query}`
- Operations: `GET /health/live`, `GET /health/ready`, `GET /metrics`
- Startup validation: `stream-prism validate --config <deployment.yaml>`
- Port result: `Result<_, PortError>` where `PortErrorKind` is translated once
  by the service boundary into `ServiceErrorKind`.
- Public error: `application/problem+json` using `ProblemDetails`.

### 3. Contracts

`POST /v2/present` accepts exactly:

```json
{
  "resource": { "url": "https://example.invalid/watch" },
  "preset": "media-server"
}
```

`preset` and `requirements` are mutually exclusive. When explicit requirements
are used, they contain `accepted_media_types`, `finite`, `random_access`,
`reconnect`, and `minimum_lifetime_seconds`. Unknown fields and bodies above
64 KiB are rejected.

Every public failure body follows RFC 9457 shape:

```json
{
  "type": "urn:stream-prism:problem:temporarily_unavailable",
  "title": "Temporarily unavailable",
  "status": 503,
  "code": "temporarily_unavailable",
  "detail": "safe bounded text",
  "correlation_id": "optional"
}
```

- `type`, `title`, `status`, and `code` are required.
- `detail` is safe-to-disclose text and is bounded to 512 characters.
- Never expose source URLs, signed queries, secret values, upstream bodies, or
  internal error chains.
- `/v2/play` success is a bodyless `307` with `Location` and exact
  `Cache-Control: no-store, private`.
- `/v2/present` success is metadata JSON only. Returning the other delivery
  variant at either route is an implementation contract violation.
- Retry only retryable transport/overload failures while the total deadline and
  attempt budget remain. A logical operation retains bounded admission
  residency across backoff; each attempt holds an execution permit only while
  executing. Jitter is request-derived to avoid synchronized retries.
- Circuit/quarantine transitions are epoch-guarded. Completion from an older
  attempt must not overwrite a newer Open or Quarantined state; quarantine is
  sticky until a new validated deployment snapshot.
- All builtin binding identity, descriptor semantics, effects, entrypoint, and
  constructability checks finish before the first RPC handshake. A deployment
  that fails any such check never becomes ready.

### 4. Validation & Error Matrix

| Condition | Status / code |
| --- | --- |
| Malformed JSON, unknown field, invalid URL/preset/requirements/play target | `400 invalid_request` |
| Resource scheme or resolver coverage is unsupported | `404 resource_not_supported` |
| No trusted implementation satisfies the requested guarantees | `422 requirements_unsatisfied` |
| Upstream rejects configured authorization | `502 upstream_unauthorized` |
| Non-retryable upstream execution failure | `502 upstream_failure` |
| Adapter violates its trusted descriptor or response contract | `502 implementation_contract_violation` |
| Admission saturation, open circuit, or exhausted retryable availability failure | `503 temporarily_unavailable` |
| Startup snapshot is not ready | `503 deployment_not_ready` |
| Total logical-operation deadline is exhausted | `504 deadline_exceeded` |
| Liveness probe while the process is running | `200 {"status":"live"}` |
| Readiness before a validated snapshot | `503 {"status":"not_ready"}` |

Startup/configuration errors are reported by stable `DeploymentErrorCode` plus
a configuration path; they are not converted into public problem responses.
Validation must reject unknown fields, invalid bounds/origins/secret refs,
untrusted definitions or records, incompatible bindings, and handshake identity
mismatches.

### 5. Good / Base / Bad Cases

- Good: a transient `503` from Present is retried with the same sealed
  invocation and idempotency identity; after success, `/v2/play/...` returns a
  safe `307` to an allowlisted HLS VOD URL.
- Base: a sole source satisfying Direct's exact contract uses the builtin
  presenter and preserves that source without claiming new seek guarantees.
- Bad: an RPC presenter returns a URL on a disallowed origin or claims
  guarantees absent from its trusted conformance record; Core returns
  `502 implementation_contract_violation` without exposing the response body.
- Bad: a builtin Direct descriptor has the wrong input contract or guarantee
  basis while another RPC binding is configured; deployment validation fails
  before making any handshake call.

### 6. Tests Required

- Route tests assert strict request decoding, preset/requirements exclusivity,
  raw escaped path/query preservation, bad scheme/authority/percent rejection,
  metadata shape, and bodyless 307 headers.
- Error-table tests assert every `ServiceErrorKind` maps to its frozen HTTP
  status, code, title, and problem type with `application/problem+json`.
- Pipeline tests assert typed port failures map once, response bodies are safe,
  requirements are enforced, and the wrong delivery variant becomes a contract
  violation.
- Operational tests assert global/per-implementation bounds, queued admission,
  deadline-bounded retries, stable idempotency, jitter, retry-permit release,
  epoch-safe circuit transitions, and sticky quarantine.
- Deployment tests assert invalid config/trust/secrets/bounds/bindings cannot
  create `ReadyDeployment`, handshake identity is exact, and invalid builtin
  metadata yields zero RPC handshake calls.
- Migration tests assert removed `/v1/*` routes return `404`; they must not keep
  legacy handlers, models, dependencies, or configuration alive.

### 7. Wrong vs Correct

Wrong: infer a concrete `mux`, `hls_vod`, or `dash_static` operation from an
`output_profile`, then translate its failures into processor-specific public
messages.

Correct: select a trusted Present implementation from requested media types and
guarantees, execute its sealed typed-port invocation, and expose only the frozen
v2 problem taxonomy.

Wrong: start RPC handshakes and discover at the first request that a builtin
binding's descriptor is incompatible.

Correct: validate every builtin binding against the immutable registry snapshot
first; only then perform required RPC handshakes and publish readiness.
