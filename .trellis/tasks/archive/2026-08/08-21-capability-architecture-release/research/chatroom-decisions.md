# Capability release chatroom decisions

Source: project Trellis channel `capability-release` on 2026-08-21.

Authoritative messages:

- skeptic final architecture ruling: seq 5
- operations/release ruling: seq 6
- architect implementation ruling: seq 7
- end-user product-surface ruling: seq 8
- contract-boundary correction: seq 10

## Settled decisions

- Keep a fixed typed `Resolve -> Present -> Render` pipeline. Do not expose a
  general DAG or user-authored workflow language.
- Capability definition, implementation descriptor, and deployment binding are
  separate. Registry selection must be deterministic and explain rejection.
- Seq 10 closed the remaining contract gaps without changing public or RPC
  wire fixtures: Resolve-issued source leases are audience-neutral; after
  selection Registry derives an unforgeable invocation grant pinned to the
  implementation/revision, exact RPC origin or builtin entrypoint, generations,
  and effects;
  materialization requires lease plus grant, and only the RPC DTO carries exact
  `allowed_recipient`. A source lease may retain a non-authorizing effect
  ceiling. Present input matching uses the closed typed `PresentInputContract`
  over a representation-count range, a non-empty aggregate required audio/video
  stream-kind set, and typed per-source requirements. Guarantee basis is exactly
  `Conformance` or `PreserveSoleSource`, both feeding the closed executable
  `PositiveRequirementsV1` positive-conjunction rule rather than an
  operator-provided rule,
  implementation/capability switch, callback, or DSL. Transports make one
  attempt; retry-relevant failures expose only private `Disconnect` or
  `HttpStatus { status, retry_after }` observations, and the service alone
  retries. Trusted definitions carry provenance and a full semantic content
  digest bound by descriptors and conformance records.
- `hls_vod` is a versioned presentation guarantee contract, not a Core output
  profile, plugin name, or MIME-only assertion.
- v0.2.0 supports builtin and RPC hosting. WASI is deferred and native DSO is
  forbidden.
- Remove/defer RSS, M3U, feed/item, and Catalog. They do not fit the three-port
  playback flow and must not be smuggled into Resolve.
- Use a dedicated yt-dlp HTTP Resolver. Do not retain universal Core JSONPath
  mapping or positional `requested_formats` logic.
- Create a clean Present RPC v2 with typed asset/requirements, contract
  fingerprint, pinned revision, total deadline, stable idempotency, guarantees,
  and expiry. Do not wrap or rename mux/profile protocol v1 in Core.
- Public surface is `POST /v2/present` and `GET /v2/play/...`; delete all
  `/v1/*` and feed routes without aliases or dual execution.
- `/v2/present` accepts `resource.url` and either preset or inline requirements;
  the latter is restricted to media type, finite, random access, reconnect, and
  minimum lifetime. Response exposes URL, media type, expiry, and guarantees.
- `/v2/play` uses the default preset and returns safe 307. Existing `.strm`
  files must change from `/v1/play` to `/v2/play` and be rescanned.
- Validation/readiness must fail before serving for missing bindings/secrets,
  incompatible RPC handshakes, invalid limits, or presets with no candidate.
- The first round requested layered bounded admission; the second Goal review
  found that capability/tenant identity and permit ownership were undefined.
  The converged v0.2 scope is one atomic global + per-implementation admission
  coordinator, a bounded cancellable FIFO that holds no execution permits, one
  total deadline, fixed-revision retry, secret-safe logs, and bounded metrics.
- Release completion requires the exact green SHA, five unique target archives
  plus checksums, and GHCR `v0.2.0`/`latest` OCI indexes with amd64+arm64.
  Docker Hub is conditional on both credentials.
- The first round proposed five logical commits. The second Goal review proved
  its C4 was not reviewable/revertible, so the final boundary is seven commits:
  RFC; domain/registry; resolver/direct/render; RPC v2; operational substrate;
  API/legacy cutover; release. Review corrections are `fixup!` commits and are
  autosquashed before first push/tag. Do not amend or mix bootstrap files.

## Rejected alternatives

- Keeping `/v1/play` because its mechanics can call the new pipeline: rejected
  because the route claims the old API contract and hides a breaking semantic
  migration.
- A generic HTTP/JSON resolver mapping DSL in Base Core: rejected because it
  recreates an implementation language and closed provider ontology.
- A processor-v1 compatibility adapter inside Core: rejected because it keeps
  mux/profile as Core semantics. Any adapter belongs outside the Core RPC v2
  boundary.
- Including WASI in v0.2.0: rejected because it expands lifecycle and security
  surface without proving any additional capability semantics.
- Preserving RSS/M3U through an improvised fourth port: rejected; a future
  Catalog RFC must justify that application layer independently.
