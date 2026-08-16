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

## Scenario: Stateless Resolve URL

### 1. Scope / Trigger

Use this contract when changing the `.strm` playback API or its target URL
parser. The endpoint is stateless and is intended for private deployments.

### 2. Signatures

- Canonical: `GET /resolve/{scheme}/{host}/{path...}?{raw_query}`
- Compatible: `GET /resolve?url={percent_encoded_url}`
- Resolver: `ProviderRegistry::resolve_stream(&self, url: &str) -> Result<String, _>`

### 3. Contracts

- Decode and validate only `scheme` and `host`.
- Preserve the escaped remaining path and raw query bytes.
- Accept only `http` and `https`; reject userinfo and malformed ports.
- Success is a temporary `307` redirect with `Cache-Control: no-store, private`.
- Do not add tokens, sessions, URL mappings, caching, or persistence.

### 4. Validation & Error Matrix

| Condition | Response |
| --- | --- |
| Scheme is not `http` or `https` | `400 Bad Request` |
| Empty, malformed, userinfo-bearing host, or invalid port | `400 Bad Request` |
| Invalid percent escape in the path | `400 Bad Request` |
| No matching provider or provider failure | Existing `500` behavior |
| Provider returns a non-HTTP(S) stream URL | `502 Bad Gateway` |

### 5. Good / Base / Bad Cases

- Good: `/resolve/https/example.com%3A8443/a%2Fb?id=1&id=2` reconstructs
  `https://example.com:8443/a%2Fb?id=1&id=2`.
- Base: `/resolve/https/example.com` enters Provider lookup without adding `/`.
- Bad: `/resolve/https/example.com:bad/file` returns `400`.

### 6. Tests Required

- Parser: assert raw query, `%2F`, and numeric `host:port` round-trip exactly.
- Router: assert canonical and legacy forms reach Provider lookup.
- Boundary: assert invalid scheme, empty/userinfo host, malformed port, and bad
  percent escape return `400`.
- Response: assert redirect status `307` and `Cache-Control` value.

### 7. Wrong vs Correct

Wrong: rely only on `Authority::port_u16()`. A textual port such as `:bad` can
be exposed as no parsed port and escape that check.

Correct: parse the authority, then explicitly validate the raw port suffix
(including bracketed IPv6 handling) as a non-empty `u16` when present.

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

- `ProviderRegistry::resolve_stream(&self, url: &str) -> Result<String, ProviderError>`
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
