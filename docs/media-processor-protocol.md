# Media Processor Protocol v1

StreamPrism Core is a stateless control plane. For a resolution containing one
video source and one audio source, Core may create one job on a configured HTTP
media processor and redirect the client to the returned playback resource.
Core never executes processor-supplied code, accepts public ffmpeg arguments,
proxies media bytes, or stores manifests and segments.

`ffmpeg-over-ip` is an execution transport rather than this HTTP contract. A
deployment may place an adapter implementing this protocol in front of local
ffmpeg, ffmpeg-over-ip, or another media engine.

## Request

Core sends `POST` to the manifest's `media_processor.endpoint` with
`Content-Type: application/json` and `Idempotency-Key: <request_id>`. Trusted
configuration may add authentication headers.

```json
{
  "version": "1",
  "request_id": "sp-4deea696b79f3a7b4c04ab09fbab1190",
  "operation": "mux",
  "sources": [
    {
      "role": "video",
      "url": "https://media.example/video?signature=redacted",
      "mime_type": "video/mp4",
      "codec": "avc1.640028",
      "headers": {}
    },
    {
      "role": "audio",
      "url": "https://media.example/audio?signature=redacted",
      "mime_type": "audio/mp4",
      "codec": "mp4a.40.2",
      "headers": {}
    }
  ],
  "output": { "profile": "hls-vod" }
}
```

Contract rules:

- `version` is exactly `"1"` and `operation` is exactly `"mux"`.
- `request_id` and the `Idempotency-Key` header carry the same stable value.
- Core owns `Content-Type` and `Idempotency-Key`; same-named configured headers
  cannot replace the protocol values.
- A retry uses the same body and idempotency key. The processor must return the
  same live session or an equivalent safe result for duplicate keys.
- Source URLs use HTTP(S). Source headers come only from trusted provider
  configuration; clients cannot supply them.
- Core does not follow HTTP redirects from the configured processor endpoint,
  preventing source URLs or processor credentials from being forwarded to an
  endpoint that was not selected in trusted configuration.
- `output.profile` is `hls-vod` or `dash-static`. Manifest configuration uses
  the corresponding names `hls_vod` and `dash_static`.

## Successful response

Return a 2xx JSON response:

```json
{
  "version": "1",
  "playback_url": "https://processor.example/sessions/abc/master.m3u8",
  "content_type": "application/vnd.apple.mpegurl",
  "expires_at": "2026-08-21T19:30:00Z"
}
```

`playback_url` must be HTTP(S). `content_type` must match the requested
profile: `application/vnd.apple.mpegurl` or `application/x-mpegurl` for HLS,
and `application/dash+xml` for DASH. `expires_at` is optional metadata; when
present it is an RFC 3339 timestamp. Core validates the response and redirects
the client to `playback_url`; it does not fetch or proxy that resource.

## Retry and error semantics

Core retries a transport disconnect and HTTP 429, 502, 503, or 504 before its
client response begins. Attempts are bounded by configuration (and Core's
upper limit), use the same idempotency key, and apply bounded backoff. A usable
numeric `Retry-After` value is honored up to Core's safety cap. Other 4xx
responses, invalid JSON, protocol mismatches, invalid URLs, and content-type
mismatches are not retried.

After attempts are exhausted, Core exposes only a safe 502, 503, or 504 class
response. It never returns processor bodies, credentials, source URLs, signed
queries, cookies, or authorization headers to the caller or logs.

## HLS VOD conformance (`hls-vod`)

Returning an ffmpeg stdout stream or an endless/event playlist is not enough
for arbitrary seek and reconnect. Before returning success, the processor must
make a finite, seekable resource available with all of these properties:

- A finite-duration playlist marked `#EXT-X-PLAYLIST-TYPE:VOD` and terminated
  by `#EXT-X-ENDLIST`.
- Stable init and media segment URLs for at least the advertised session
  lifetime; expiry is tied to that lifetime, not the first HTTP connection.
- Correct manifest and segment content types.
- Working `GET` and probe-friendly `HEAD` behavior.
- Segment availability by target time after disconnect/reconnect, including
  requests that start near the middle or end of the asset.
- No dependency on one continuously open upstream client connection.

Suggested service-level tests should fetch the playlist, verify VOD markers,
disconnect, reconnect, request a segment around multiple target timestamps,
and validate duration/codecs using media-aware tooling such as ffprobe.

## Static DASH conformance (`dash-static`)

The processor must publish an MPD with `type="static"`, finite duration, and
`application/dash+xml`. Initialization and media segments must remain stable
and independently retrievable for the advertised session lifetime. Reconnect
and target-time segment checks are equivalent to HLS VOD.

## Ownership and acceptance boundary

StreamPrism's automated tests use a deterministic in-process mock HTTP
processor to verify request shape, response validation, retries, and stable
idempotency. They do not claim that a deployable processor produces valid
media. Processor-side HLS/DASH conformance, storage cleanup, process
supervision, egress/SSRF policy, resource limits, and ffmpeg-over-ip integration
belong to the separate processor service.

Emby for Kodi Next Gen compatibility is a manual downstream validation after a
conforming processor is deployed; Emby and Kodi are not Core test dependencies.
