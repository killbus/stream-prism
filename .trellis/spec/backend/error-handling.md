# Error Handling

> How errors are handled in this project.

---

## Overview

<!--
Document your project's error handling conventions here.

Questions to answer:
- What error types do you define?
- How are errors propagated?
- How are errors logged?
- How are errors returned to clients?
-->

(To be filled by the team)

## Scenario: Stateless Versioned Playback URL

### 1. Scope / Trigger

Use this contract when changing the `.strm` playback API, its target URL
parser, or the separate JSON resolution API. Both endpoints are stateless and
are intended for private deployments.

### 2. Signatures

- Playback: `GET /v1/play/{scheme}/{host}/{path...}?{raw_query}`
- JSON: `POST /v1/resolve` with `{ "version": "1", "url": "https://..." }`
- Resolver: `ProviderRegistry::resolve_stream(&self, url: &str) -> Result<PlaybackTarget, _>`

### 3. Contracts

- Decode and validate only `scheme` and `host`.
- Preserve the escaped remaining path and raw query bytes.
- Accept only `http` and `https`; reject userinfo and malformed ports.
- Success is a temporary `307` redirect with `Cache-Control: no-store, private`.
- JSON success returns only the version and final playback URL, never component
  source URLs.
- Unversioned `/resolve`, `/resolve/*`, query-based `url`, and `format=json`
  playback forms are deliberately unregistered and return `404`.
- Do not add tokens, sessions, URL mappings, caching, or persistence.

### 4. Validation & Error Matrix

| Condition | Response |
| --- | --- |
| Scheme is not `http` or `https` | `400 Bad Request` |
| Empty, malformed, userinfo-bearing host, or invalid port | `400 Bad Request` |
| Invalid percent escape in the path | `400 Bad Request` |
| No matching provider or generic provider transport failure | Existing `500` behavior |
| Provider execution timeout (`exit_code == -1`) | `504 Gateway Timeout` |
| Other provider execution failure | `502 Bad Gateway` |
| Provider returns a non-HTTP(S) stream URL | `502 Bad Gateway` |

### 5. Good / Base / Bad Cases

- Good: `/v1/play/https/example.com%3A8443/a%2Fb?id=1&id=2` reconstructs
  `https://example.com:8443/a%2Fb?id=1&id=2`.
- Base: `/v1/play/https/example.com` enters Provider lookup without adding `/`.
- Bad: `/v1/play/https/example.com:bad/file` returns `400`.
- Removed: every unversioned `/resolve` playback form returns `404`.

### 6. Tests Required

- Parser: assert raw query, `%2F`, and numeric `host:port` round-trip exactly.
- Router: assert `/v1/play` and `POST /v1/resolve` reach Provider lookup.
- Migration: assert every unversioned `/resolve` form returns `404`.
- Boundary: assert invalid scheme, empty/userinfo host, malformed port, and bad
  percent escape return `400`.
- Response: assert redirect status `307`, `Cache-Control`, and versioned JSON
  containing only the final playback URL.

### 7. Wrong vs Correct

Wrong: rely only on `Authority::port_u16()`. A textual port such as `:bad` can
be exposed as no parsed port and escape that check.

Correct: parse the authority, then explicitly validate the raw port suffix
(including bracketed IPv6 handling) as a non-empty `u16` when present.

---

## Scenario: One-Step Composite Media Processing

### 1. Scope / Trigger

Use this contract when a provider maps one video source and one audio source
and StreamPrism must obtain a final playback target from an external HTTP
media processor. Core remains a stateless control plane: it neither streams
media bytes nor owns the processor's manifests, segments, or session lifetime.

### 2. Signatures

- Resolver: `ProviderRegistry::resolve_stream(&self, url: &str) -> Result<PlaybackTarget, ProviderError>`
- Processor client: `ProcessorClient::process(&self, config, resolution, request_id) -> Result<PlaybackTarget, ProviderError>`
- Processor request: `POST media_processor.endpoint` with protocol JSON and
  `Idempotency-Key: <request_id>`
- Public responses: `GET /v1/play/*` redirects to the final playback URL;
  `POST /v1/resolve` returns that URL in versioned JSON.

### 3. Contracts

- Accept exactly one `video` and one `audio` source for the composite path.
- Send protocol version `"1"`, operation `"mux"`, both typed sources, and an
  `hls-vod` or `dash-static` output profile in one processor request shape.
- Derive one stable request ID from the provider, target, complete normalized
  source data, and output profile. Reuse both the same serialized body and the
  same `Idempotency-Key` for every retry.
- Retry transport disconnects and HTTP `429`, `502`, `503`, and `504` only
  before the client response begins. Attempts are bounded to `1..=5`; usable
  `Retry-After` values are honored only up to the safety cap.
- Processor timeouts are `1..=120` seconds per attempt. Processor request and
  response bodies are bounded; configured protocol headers cannot override
  Core's `Content-Type` or `Idempotency-Key`.
- Do not follow processor redirects. Validate the returned protocol version,
  HTTP(S) playback URL, profile-specific content type, and optional RFC 3339
  expiry before returning a target.
- Log only processor/playback hosts, status, and attempt metadata. Never log
  signed source/playback queries, configured headers, credentials, or response
  bodies.

### 4. Validation & Error Matrix

| Condition | Public response |
| --- | --- |
| Composite source has no configured processor | `502 Media resolution failed` |
| Invalid source URL, response JSON, playback URL, profile MIME, or expiry | `502 Media resolution failed` |
| Non-retryable processor 4xx | One attempt, then `502 Media resolution failed` |
| Exhausted processor `502` | `502 Media resolution failed` |
| Exhausted processor `429`/`503` or transport disconnect | `503 Media processor unavailable` |
| Exhausted processor `504` or per-attempt timeout | `504 Media processor timed out` |
| Invalid trusted processor configuration | `500 Media processor is misconfigured` |

### 5. Good / Base / Bad Cases

- Good: a video/audio resolution receives one HLS VOD URL after a transient
  `503`; both attempts carry the identical request body and idempotency key.
- Base: one muxed source bypasses the processor and retains the direct `307`
  path.
- Bad: a processor returns a live-stream MIME for an `hls-vod` request, a
  `file:` URL, or malformed JSON; Core rejects it without retrying or exposing
  the body.

### 6. Tests Required

- Mapper: assert one video plus one audio source, including metadata and
  trusted static headers, without provider-specific Rust branches.
- Processor mock: assert request version/operation/profile/source shape,
  protected headers, and exactly one successful call.
- Retry: cover `429`, `502`, `503`, `504`, transport disconnect, bounded
  exhaustion, timeout, stable idempotency, and one-attempt non-retryable 4xx.
- Validation: reject oversized bodies/metadata, non-HTTP(S) URLs, wrong
  protocol version, wrong profile MIME, invalid expiry, and unknown fields.
- Routes: assert safe `502`/`503`/`504` bodies, direct/composite `307`, and that
  JSON exposes only the final playback URL.

### 7. Wrong vs Correct

Wrong: generate a new idempotency key after a disconnect, or return an ffmpeg
stdout stream and claim it supports arbitrary seek.

Correct: retry the identical job identity before the Core response begins and
redirect only to a processor-owned, reconnect-safe HLS VOD or static DASH
resource with stable segments for its advertised lifetime.

---

## Error Types

<!-- Custom error classes/types -->

(To be filled by the team)

---

## Error Handling Patterns

<!-- Try-catch patterns, error propagation -->

(To be filled by the team)

---

## API Error Responses

<!-- Standard error response format -->

(To be filled by the team)

---

## Common Mistakes

<!-- Error handling mistakes your team has made -->

### Provider wrapper execution envelope

#### 1. Scope / Trigger

Use this contract for provider responses from `ytdlp-http-wrapper` and any
provider exposing the same response envelope.

#### 2. Signatures

- `ProviderRegistry::resolve_stream(&self, url: &str) -> Result<PlaybackTarget, ProviderError>`
- `ProviderError::Execution { exit_code: i64, stderr: String }`

#### 3. Contracts

- HTTP 2xx only means the wrapper request completed; a numeric `exit_code`
  carries process success or failure.
- `exit_code == 0` and an absent or non-numeric `exit_code` are accepted.
- A numeric nonzero exit is rejected before `stdout` is mapped. Only the first
  trimmed stderr line, bounded to 512 characters, is retained for logs.
- Clients receive `504 Provider execution timed out` for `exit_code == -1`;
  other execution failures receive `502 Provider execution failed`.
- Successful resolution logs only the destination host, never the signed URL.

#### 4. Validation & Error Matrix

| Condition | Response |
| --- | --- |
| Missing/non-numeric `exit_code` | Existing mapping flow |
| `exit_code == 0` | Existing mapping flow |
| `exit_code == -1` | `504 Gateway Timeout` |
| Other numeric nonzero exit | `502 Bad Gateway` |
| Successful envelope maps to non-HTTP(S) URL | `502 Bad Gateway` |

#### 5. Good / Base / Bad Cases

- Good: `{ "exit_code": 0, "stdout": "https://cdn.example/video" }` maps normally.
- Base: `{ "stdout": "https://cdn.example/video" }` remains compatible.
- Bad: `{ "exit_code": 1, "stdout": "", "stderr": "Incomplete ID" }`
  returns a provider execution error before URL validation.

#### 6. Tests Required

- Assert zero, absent, and non-numeric exit codes remain accepted.
- Assert nonzero exit returns the bounded first stderr line.
- Assert `-1` maps to 504 and another nonzero value maps to 502.
- Assert malformed successful output remains distinct from execution failure.

#### 7. Wrong vs Correct

Wrong: treat HTTP 200 with empty `stdout` as a successful provider response and
return a generic invalid URL error.

Correct: inspect numeric `exit_code` at `invoke_action`, reject nonzero exits,
and map the typed error to a safe status/message at the resolve route.
