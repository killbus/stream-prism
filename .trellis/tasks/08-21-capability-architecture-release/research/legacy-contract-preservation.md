# Legacy contract facts to preserve during v2 replacement

Sources inspected on 2026-08-21:

- `docs/media-processor-protocol.md`
- `.trellis/spec/backend/error-handling.md`
- `.trellis/spec/backend/logging-guidelines.md`
- current `src/routes.rs`, `src/provider.rs`, and `src/processor.rs`

The v1 ontology is removed, but these proven constraints remain applicable:

- Validate HTTP(S), authority, raw port, percent encoding, and size bounds while
  preserving escaped target path and raw query for `.strm` playback.
- Temporary redirects use 307 and `Cache-Control: no-store, private`.
- HTTP success from the yt-dlp wrapper does not imply command success; numeric
  nonzero `exit_code` must fail before stdout mapping and stderr diagnostics are
  bounded to a safe first line.
- External service redirects are disabled. Core-owned protocol headers cannot
  be overridden by configured headers.
- Retryable transport classes are disconnect and 429/502/503/504; deterministic
  4xx/schema/URL/guarantee failures are not retried.
- A retry reuses the same body and request-local idempotency key. v2 additionally
  pins contract fingerprint and implementation revision.
- Source and playback URLs, queries, headers, credentials, response bodies, and
  secret values are not returned or logged.
- A valid HLS VOD result has `#EXT-X-PLAYLIST-TYPE:VOD`, `#EXT-X-ENDLIST`, correct
  content types, GET and HEAD, stable independently retrievable init/media
  segments, middle/end seeking after reconnect, and lifetime-aligned expiry.
- Core does not claim media conformance from a protocol mock. v0.2 release
  preflight must run a real data-plane conformance harness.

The following v1 facts are deliberately not preserved:

- `ProviderManifest`, universal JSONPath mapping, feed/item requirements;
- `MediaRole::Muxed`, direct/composite source-count branching;
- processor `operation: mux`, `OutputProfile`, and processor-owned config;
- `/v1/*`, RSS/M3U routes, compatibility aliases, and v1 response envelopes.
