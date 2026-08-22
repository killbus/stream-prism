# StreamPrism v0.2.0 technical specification

This document is the operator-facing map of the live v0.2.0 contract. The
normative architecture is [the capability architecture RFC](docs/capability-architecture-rfc.md),
and exact public/RPC payloads are frozen under [`schemas/v2/`](schemas/v2/README.md).

## Control-plane boundary

StreamPrism executes exactly `Resolve@1 -> Present@1 -> Render@1`. Core passes
typed descriptions and request-scoped locator leases; it is not a media proxy,
packager, segment store, workflow engine, or user-authored graph runner.

The stable IRs are `ResourceRef@1`, `MediaAsset@1`,
`PresentationRequirements@1`, `PresentationRef@1`, and `Delivery@1`. A media
asset contains one or more representations with typed audio/video streams and
evidence-backed source facts. Unknown evidence cannot satisfy a positive
requirement.

## Trust and selection

Capability definitions, implementation descriptors, conformance records,
deployment bindings, and named presets are separate objects. An operator trust
bundle supplies content-addressed definitions/descriptors and signed or
explicitly allowlisted records. Deployment YAML may enable and bind these
objects but cannot manufacture guarantees.

Registry selection is deterministic for an immutable generation. It first
matches the closed input contract, derives candidate guarantees from either
conformance or preservation of one proven source, and applies the single
`positive-requirements.v1` conjunction. Health may remove a candidate but never
weaken requirements or change a sealed revision. Contract violations quarantine
that revision.

## Hosting

v0.2.0 supports builtin and RPC implementations. Resolve and safe Render are
builtin release components. A production HLS Present implementation is an
external RPC v2 service with exact handshake identity, origin/effect grants,
bounded admission, one-attempt transport semantics, and service-owned retry.
WASI is deferred and native Rust dynamic libraries are forbidden.

The external HLS service owns all data-plane responsibilities: source egress,
credential application, ffmpeg or equivalent execution, playlist/segment
publication, stable lifetime, capacity, and cleanup. Its `application/vnd.apple.mpegurl`
claim is accepted only when a trusted conformance record proves finite VOD,
random access, reconnect, and lifetime behavior.

## Public and operational HTTP

The complete public routing surface is:

| Route | Result |
| --- | --- |
| `POST /v2/present` | Strict preset/inline/default request; playback metadata |
| `GET /v2/play/*target` | Default preset; temporary 307 with private/no-store caching |
| `GET /health/live` | Process/event-loop liveness only |
| `GET /health/ready` | Safe readiness after trust, preset viability, and handshakes |
| `GET /metrics` | Frozen bounded-label Prometheus series |

Problem responses follow RFC 9457 and the exhaustive stable table in the RFC.
No upstream body, locator, endpoint, URL, header, secret, or configuration path
crosses the public boundary.

## Deployment contract

One strict version-2 YAML file is selected with `--config` or
`STREAM_PRISM_CONFIG`. It references a separate `stream-prism-trust/1` JSON
bundle, trusted definition/record digests, playback-origin policy, exact
bindings, `env://` secrets, global and per-implementation limits, presets, and
`default_play_preset`. Unknown or legacy keys are rejected.

`stream-prism validate --config PATH` executes the same parse, semantic checks,
secret resolution, trust loading, registry creation, and RPC handshake used by
server startup. A successful syntax-only parse is not readiness evidence.

## Release contract

The release pipeline is fail-closed:

1. CI, Docker, and release preflight run on one immutable
   `release-candidate/v0.2.0-N` SHA and again on the fast-forwarded main SHA.
2. Five locked target builds produce four target-qualified tarballs, one
   target-qualified Windows zip, and five SHA-256 files.
3. The reference Presenter directly packages real split A/V with pinned ffmpeg
   and proves VOD/ENDLIST, MIME, GET/HEAD, middle/end seek,
   disconnect/reconnect, lifetime, and idempotency.
4. Production digest code creates an allowlisted, artifact/SHA/suite-bound
   record. The packaged Core consumes that exact record and completes the public
   HLS/307 flow twice.
5. The annotated tag must peel to remote main. Release reuses the exact
   main-preflight bytes, stays draft while all ten assets and notes are checked,
   then publishes.
6. GHCR `v0.2.0` and `latest` must resolve to the same two-platform
   amd64/arm64 OCI index. Docker Hub is copied and checked only when the complete
   credential pair exists.

The integration reference Presenter is not a supported production service and
does not alter Core's no-media-bytes boundary.
