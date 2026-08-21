# Media Processor Protocol v1 (superseded)

Media Processor Protocol v1 is superseded by the accepted
[StreamPrism Capability Architecture RFC](./capability-architecture-rfc.md) and
Present RPC v2. It is not implemented, accepted, translated, or aliased by
StreamPrism v0.2.0. In particular, `operation: mux`, output profiles, positional
video/audio roles, and provider-owned processor configuration are historical
concepts rather than Core contracts.

The old wire request and response shapes are intentionally no longer published
as an implementable protocol. Deployments that still need a processor-v1
adapter must place it outside Core, behind a conforming and trusted Present RPC
v2 implementation.

Only these protocol-independent facts are retained:

- External-service redirects are disabled. Core-owned protocol headers cannot
  be overridden by deployment headers.
- A retry reuses byte-identical request bytes and the same request-local
  idempotency identity. Only disconnect and 429/502/503/504 are retryable, and
  only within the bounded total deadline.
- Source/playback URLs, queries, headers, credentials, response bodies, and
  secrets are never returned or logged.
- A conforming HLS VOD has `#EXT-X-PLAYLIST-TYPE:VOD`, `#EXT-X-ENDLIST`, correct
  content types, GET and HEAD support, stable independently retrievable
  segments, middle/end seek after reconnect, and lifetime-aligned expiry.
- A protocol mock cannot establish media conformance; the v0.2.0 release gate
  runs a real data-plane suite.

The historical audit trail is preserved in
[`legacy-contract-preservation.md`](../.trellis/tasks/08-21-capability-architecture-release/research/legacy-contract-preservation.md).
