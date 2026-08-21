# Design: Composable media response processing

## Boundary

StreamPrism Core remains a control-plane service. It resolves provider output,
chooses the direct or composite path, optionally creates one processing job,
and returns a temporary redirect. Media bytes, manifests, segments, and session
lifetime belong to the external media processor.

This preserves the existing stateless Core while allowing a processor adapter
to use local ffmpeg, `ffmpeg-over-ip-client`, or another implementation.

## Data Model

Replace the resolver's internal `String` result with a normalized model:

```text
MediaResolution
  sources: Vec<MediaSource>

MediaSource
  role: muxed | video | audio
  url: HTTP(S)
  mime_type: optional
  codec: optional
  headers: trusted optional request headers
```

The provider manifest supplies required declarative JSONPath stream mappings.
There are no implicit legacy fallbacks. A direct wrapper stdout uses an
explicit `$` mapping; a provider can declare fixed component mappings, for
example video from `$.requested_formats[0].url` and audio from
`$.requested_formats[1].url`, without Core knowing yt-dlp field semantics.

## Resolution Flow

```text
Client GET /v1/play/{target}
  -> provider selection
  -> provider action
  -> response envelope validation
  -> MediaResolution mapping
       -> one muxed source: validate -> 307
       -> video + audio: processor client -> validate -> 307
       -> unsupported shape: typed mapping error
```

`POST /v1/resolve` accepts a versioned JSON request and returns a versioned JSON
response containing only the final playback URL, never signed component source
URLs. Playback and diagnostic semantics are no longer multiplexed through a
query parameter.

## Processor Protocol

Core calls one configured versioned HTTP endpoint:

```json
{
  "version": "1",
  "request_id": "stable-idempotency-value",
  "operation": "mux",
  "sources": [
    {"role": "video", "url": "https://...", "headers": {}},
    {"role": "audio", "url": "https://...", "headers": {}}
  ],
  "output": {"profile": "hls-vod"}
}
```

The same value is sent in `Idempotency-Key`. The processor returns:

```json
{
  "version": "1",
  "playback_url": "https://processor/sessions/.../master.m3u8",
  "content_type": "application/vnd.apple.mpegurl",
  "expires_at": "optional RFC 3339 timestamp"
}
```

The processor must make repeated requests with the same idempotency key return
the same live session or an equivalent safe result.

## Retry Policy

- Retry transport disconnects and HTTP 429/502/503/504.
- Do not retry other 4xx responses.
- Use a small bounded attempt count with exponential backoff and jitter.
- Honor bounded `Retry-After` values.
- Reuse the idempotency key on every attempt.
- No retry occurs after the route has emitted its final response.

Exact attempt/backoff constants are implementation details but must be covered
by deterministic tests with paused/fake time where practical.

## Delivery Profiles

### Direct

One muxed HTTP(S) URL produces the current 307 response. This is the zero-media-
bandwidth fast path.

### HLS VOD processor output

The default processor profile must provide:

- a finite VOD playlist with stable duration;
- `#EXT-X-PLAYLIST-TYPE:VOD` and `#EXT-X-ENDLIST`;
- stable init/media segment URLs for the advertised session lifetime;
- correct manifest and segment content types;
- `HEAD` and `GET` behavior suitable for probing;
- target-time segment access after disconnect/reconnect;
- session expiry based on documented lifetime, not the first HTTP connection.

### Static DASH processor output

A static MPD must advertise finite duration, correct DASH MIME, and stable
init/media segment URLs for its advertised session lifetime. DASH support does
not replace HLS VOD as the default profile.

## Configuration Shape

The provider manifest gains an optional `media_processor` block and requires a
`response_mapping.stream` block. Direct-only manifests remain valid by mapping
one explicit `direct_url`.

```yaml
media_processor:
  endpoint: "http://media-processor:8090/v1/process"
  output_profile: "hls_vod"
  timeout_seconds: 15
  max_attempts: 3
  headers:
    Authorization: "Bearer deployment-secret"

response_mapping:
  unpack_field: "$.stdout"
  stream:
    direct_url: "$.url"
    components:
      - role: "video"
        url: "$.requested_formats[0].url"
        mime_type: "$.requested_formats[0].mime_type"
        codec: "$.requested_formats[0].vcodec"
      - role: "audio"
        url: "$.requested_formats[1].url"
        mime_type: "$.requested_formats[1].mime_type"
        codec: "$.requested_formats[1].acodec"
```

`direct_url`, `mime_type`, and `codec` are JSONPath expressions. Component URL
paths are required when the direct path is absent. Component headers, when
needed, are trusted static manifest configuration rather than values accepted
from public client requests.

`output_profile` accepts `hls_vod` and `dash_static`, with `hls_vod` as the
default. The processor response content type must match the requested profile.
Processor auth headers are redacted from diagnostics. New nested structures
reject unknown fields in both the JSON schema and serde decoding.

## Errors

Add typed error variants for:

- unsupported composite resolution;
- processor HTTP status;
- processor timeout/unavailability;
- invalid processor response;
- invalid source/playback URL.

Routes map these to safe 502/503/504 responses. Logs include provider/processor
identity, status, attempt, and destination host only.

## Compatibility and Migration

- This is an intentional pre-1.0 breaking migration. The unversioned
  `/resolve/*`, `/resolve?url=...`, and `?format=json` contracts are removed.
- `/v1/play/{scheme}/{host}/{path...}` becomes the durable playback identifier
  and retains temporary 307 behavior for direct and processed outputs.
- `POST /v1/resolve` owns JSON resolution and is not a playback endpoint.
- RSS/M3U formatters and all shipped provider manifests migrate atomically.
- Existing `.strm` and generated feed URLs require one-time regeneration.
- Raw-string/`$.url`/`$.entries[0].url` guessing is removed; providers express
  the desired path through `response_mapping.stream`.
- Documentation and fixtures show how YouTube can opt into structured
  `bestvideo+bestaudio/best` output when a processor is configured. The shipped
  default YouTube manifest retains its direct selector so a default deployment
  is not made unusable by a missing external service.
- No Core session, database, cache, or token mapping is introduced.

## Security

- Validate every source and playback URL as HTTP(S).
- Never log full signed URLs or headers.
- Prevent public clients from choosing processor endpoints, profiles, or
  arbitrary operations.
- Limit source/header sizes and processor response sizes.
- Processor deployments must apply their own SSRF/egress policy because they
  fetch the supplied media sources.

## Alternatives Rejected

- **Core streams ffmpeg stdout:** cannot naturally satisfy arbitrary seek and
  makes Core a long-lived media data plane.
- **Core owns HLS sessions:** breaks the current stateless boundary and adds
  storage, cleanup, concurrency, and recovery concerns.
- **Arbitrary code/WASM/dylib plugins:** unnecessary execution and supply-chain
  risk for a single external processing step.
- **Direct ffmpeg-over-ip protocol in Core:** couples Core to one execution
  transport; an HTTP adapter keeps processors replaceable.

## Deferred Follow-up

A separate processor service will implement `hls_vod`, process supervision,
session/segment lifetime, resource limits, local ffmpeg or ffmpeg-over-ip
execution, and media-level conformance using ffprobe. It is deliberately not a
child deliverable of this Core task.

## Rollout and Rollback

The processor feature is opt-in per provider. Removing processor configuration
and using an explicit direct mapping returns behavior to the single-source
path. Rolling back the public API requires regenerating `.strm` files back to
the old endpoint; no persisted Core state requires cleanup.
