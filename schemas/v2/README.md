# StreamPrism v2 wire schemas

These Draft 2020-12 schemas are the normative JSON shapes for the v0.2 public
API and Present RPC v2. Domain, trust, HTTP, lifecycle, and release semantics
that JSON Schema cannot express are normative in
[`../../docs/capability-architecture-rfc.md`](../../docs/capability-architecture-rfc.md).

| Boundary | Schema | Valid fixtures |
| --- | --- | --- |
| `POST /v2/present` request | `public-present-request.schema.json` | `fixtures/public-present-request-*.json` |
| `POST /v2/present` success | `public-present-response.schema.json` | `fixtures/public-present-response-*.json` |
| Public RFC 9457 error | `problem.schema.json` | `fixtures/problem-*.json` |
| Present RPC handshake | `present-rpc-handshake.schema.json` | `fixtures/present-rpc-handshake.json` |
| Present RPC execution request | `present-rpc-request.schema.json` | `fixtures/present-rpc-request-*.json` |
| Present RPC execution success | `present-rpc-success.schema.json` | `fixtures/present-rpc-success-*.json` |
| Present RPC execution error | `present-rpc-error.schema.json` | `fixtures/present-rpc-error-*.json` |

`common.schema.json` owns every shared wire definition. Validators must load it
as a referenced schema rather than copying its definitions into consumers.
`contract-manifest.json` freezes the Present RPC v2 schema bundle fingerprint
and the exact member artifact digests.

Artifact, conformance, evidence, and auth-scope digests in fixtures are
non-secret examples, not trusted conformance evidence. The RPC
`schema_fingerprint` is the real frozen bundle fingerprint so examples exercise
the v0.2 identity. For RPC error fixtures, the HTTP status is part of the
filename because the exact body contains only `protocol` and `code`; the RFC's
status/code table is authoritative.

Schema limits count JSON characters and object/array members. Implementations
must additionally enforce the RFC's UTF-8 byte limits, aggregate body/header
limits, absolute-deadline window, URL/origin policies, unique representation
IDs, timestamp equality, trust equality, and requirement entailment.
