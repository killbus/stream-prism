# Composable media response processing

## Goal

Allow StreamPrism to resolve both already-muxed media and modern split
video/audio sources. A direct source must retain the current lightweight 307
path. A composite source must be handed to one controlled media processor step
that produces a seekable playback resource suitable for a `.strm` consumer.

Establish `/v1/play` as the first stable public playback contract. Existing
unversioned resolve routes and implicit provider response shapes are pre-1.0
interfaces and are intentionally replaced rather than carried forward.

The feature must preserve StreamPrism Core's provider-neutral design. Core must
not acquire compile-time knowledge of YouTube, yt-dlp, ffmpeg-over-ip, Emby, or
Kodi.

## Background

- The current resolver collapses every successful provider response to one
  `String` URL. This cannot represent `bestvideo+bestaudio` output.
- The current YouTube provider selects `best[ext=mp4]/best`, which favors a
  single muxed file but may sacrifice quality or fail when no acceptable muxed
  format exists.
- `ffmpeg-over-ip` is an ffmpeg-compatible remote execution transport, not an
  HTTP API that accepts source URLs and returns a playback URL. Integrating it
  cleanly requires an HTTP media-processor adapter.
- Seekable on-demand playback requires a stable resource such as a VOD
  manifest and segments. A one-way ffmpeg stdout stream cannot by itself
  satisfy arbitrary seek and reconnect behavior.
- Emby for Kodi Next Gen is the intended final consumer, but Emby/Kodi runtime
  behavior is explicitly excluded from automated project acceptance. The user
  will perform that final compatibility check.

## Requirements

- R1. Normalize a provider resolution into one or more typed media sources.
  Each source has a role (`muxed`, `video`, or `audio`), an HTTP(S) URL, and
  optional MIME/codec/header metadata.
- R2. Every provider manifest must declare an explicit
  `response_mapping.stream`; Core must not guess raw-string, `$.url`, or
  `$.entries[0].url` response shapes.
- R3. `GET /v1/play/{scheme}/{host}/{path...}` is the stable `.strm` playback
  entry point. A single muxed source returns a temporary 307 redirect with
  `Cache-Control: no-store, private`.
- R4. A composite video/audio result invokes at most one configured HTTP media
  processor. Arbitrary executable plugins, dynamic libraries, recursive
  pipelines, and provider-supplied ffmpeg arguments are forbidden.
- R5. The processor request uses a versioned, provider-neutral JSON contract
  and a stable idempotency key. A successful response identifies one HTTP(S)
  playback URL and its content type/expiry metadata.
- R6. Core validates the processor response and redirects the client to the
  returned playback URL. Core does not proxy media bytes or own processor
  session/segment state in the base design.
- R7. A processor intended for `.strm` playback must expose a seekable VOD
  resource. Core recognizes HLS VOD and static DASH processor profiles; HLS
  VOD is the default.
- R8. Processor transport disconnects, HTTP 429, and retryable 5xx responses
  are retried only before a client response begins. Retries are bounded and
  reuse the same idempotency key; `Retry-After` is honored when usable.
- R9. `POST /v1/resolve` is the separate JSON diagnostic/integration API and
  returns the final playback URL without exposing component URLs. The existing
  unversioned path/query `/resolve` forms and `?format=json` are removed.
- R10. RSS/M3U formatters generate only the canonical `/v1/play` form. Existing
  `.strm`/feed output must be regenerated once during this pre-1.0 migration.
- R11. Logs must not expose signed source or playback query strings, cookies,
  authorization headers, or processor secrets.
- R12. Automated acceptance must not install, start, or depend on Emby, Kodi,
  Emby for Kodi Next Gen, Chromecast, or other closed/client-specific systems.
- R13. This task delivers the Core protocol/client and deterministic mock
  contract tests only. A deployable ffmpeg/ffmpeg-over-ip processor is a
  separate follow-up service and is not required for this task to pass.

## Constraints

- Source and processor playback URLs are limited to HTTP(S).
- Processor headers and credentials come from trusted configuration, not from
  public request parameters.
- Provider manifests remain declarative and reject unknown fields.
- `/v1/play` is a durable external identifier and must remain stable after this
  migration; older unversioned routes carry no compatibility promise.
- The implementation must distinguish provider execution failure, invalid
  resolution data, processor unavailability, processor timeout, and invalid
  processor output.

## Out of Scope

- Emby/Kodi automated acceptance or compatibility guarantees.
- DRM/license acquisition.
- User-selectable arbitrary ffmpeg command lines.
- Multi-stage processing graphs.
- Core-owned HLS/DASH segment storage.
- An in-repository reference processor or bundled ffmpeg/ffmpeg-over-ip
  runtime.
- Transparent retry after manifest or media bytes have begun streaming.
- Compatibility aliases for `/resolve`, `/resolve?url=`, or `?format=json`.
- Implicit legacy provider stream mappings.

## Acceptance Criteria

- [x] AC1: Migrated single-URL providers resolve through explicit stream
      mappings and `/v1/play` produces a 307 plus
      `Cache-Control: no-store, private`.
- [x] AC2: A fixture matching split video/audio provider output maps to two
      correctly typed sources without provider-specific Rust logic.
- [x] AC3: Composite resolution sends the documented versioned request to a
      configured processor and redirects to a valid returned playback URL.
- [x] AC4: Missing processor configuration for a composite result produces a
      typed, safe client error rather than treating multiple URLs as one URL.
- [x] AC5: Invalid/non-HTTP(S) source and processor URLs are rejected without
      leaking their query strings.
- [x] AC6: Processor 429, 502, 503, 504, and transport-disconnect fixtures are
      retried with a bounded policy and a stable idempotency key; non-retryable
      4xx responses are attempted once.
- [x] AC7: Processor timeout and exhausted retry responses map to documented
      503/504/502 outcomes with safe bodies.
- [x] AC8: The processor protocol document defines HLS VOD requirements:
      finite duration, stable segments, `#EXT-X-ENDLIST`, correct MIME,
      `HEAD`/`GET`, reconnect-safe lifetime, and target-time segment access;
      it also defines equivalent finite-duration/static MPD requirements.
- [x] AC9: Deterministic in-process mock processor tests validate the HTTP
      request/response contract and retry behavior without ffmpeg, Emby,
      Kodi, or external network access. Processor-side HLS/DASH conformance is
      documented for the follow-up service rather than claimed by Core tests.
- [x] AC10: README/SPECS/provider schema describe direct and composite response
      behavior, the intentional pre-1.0 breaking migration, security
      boundaries, and the manual Emby handoff.
- [x] AC11: `/v1/resolve` returns only the final playback URL in versioned JSON;
      RSS/M3U emit `/v1/play`; all unversioned `/resolve` forms return 404.

## Notes

- Final Emby for Kodi Next Gen validation is performed by the user after the
  Core protocol suite passes and a processor service is available.
- Existing `.strm` files and generated feed URLs must be regenerated once to
  adopt `/v1/play`; this deliberate migration buys one clean stable contract.
- A reference processor should be planned as a separate deployable service so
  its session storage, process supervision, resource limits, and
  ffmpeg-over-ip integration do not leak into Core.
