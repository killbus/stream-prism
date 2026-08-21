# Research: media response and consumer compatibility

## Current repository evidence

- `src/provider.rs`: `resolve_stream` returns one `String` after invoking one
  provider action.
- `src/mapper.rs`: stream mapping accepts a raw string, `$.url`, or
  `$.entries[0].url`.
- `providers/youtube.yaml`: yt-dlp uses `-g -f best[ext=mp4]/best`, selecting a
  single direct format.
- `src/routes.rs`: successful output is validated as HTTP(S) and returned as a
  307 redirect, or as `{ "url": ... }` for the legacy JSON option.
- `.trellis/spec/backend/error-handling.md`: the existing stateless resolve
  contract forbids Core sessions, caching, or persistent URL mappings.

## ffmpeg-over-ip

Repository: <https://github.com/steelbrain/ffmpeg-over-ip>

- It provides an ffmpeg-compatible client/server execution tunnel.
- The client forwards ffmpeg arguments; stdout/stderr are streamed back and the
  exit code is preserved.
- It does not expose an HTTP API that creates a seekable playback session.
- A separate processor adapter must own HTTP session creation, manifests,
  segments, cleanup, and the invocation of `ffmpeg-over-ip-client`.

## Seek implications

- A complete seekable file can support byte ranges.
- A one-way live mux pipe cannot map an arbitrary future output byte offset to
  two independent input streams.
- VOD HLS/DASH solves time-based seek through a manifest-to-segment timeline,
  but requires stable session resources beyond the first HTTP connection.

## Emby/Kodi evidence and acceptance boundary

- Emby documents `.strm` as a URL/path indirection whose success depends on the
  referenced protocol and media format.
- The supplied Emby forum case showed `.strm -> m3u8` seeking working in Web and
  Android, with a Chromecast seek defect fixed in Emby 4.8.0.39 beta.
- Kodi InputStream Adaptive officially supports HLS and MPEG-DASH and documents
  direct `.strm` examples.
- The target deployment uses Emby for Kodi Next Gen rather than Kodi reading the
  source `.strm` directly.
- Current `MediaBrowser/plugin.video.emby` code checks an Emby static stream for
  remote content. It directs Kodi to Emby's static stream on success and to
  Emby's `main.m3u8` path when direct play fails or codec/bitrate settings
  require transcoding.
- Therefore Kodi's direct `.strm` properties are not the main compatibility
  boundary. The user will validate the final Emby for Kodi Next Gen chain.

## Planning conclusion

Keep StreamPrism Core stateless and define one external HTTP media-processor
contract. Require HLS VOD conformance for seek/reconnect behavior, but exclude
Emby/Kodi from automated acceptance.

After first-principles review, retain the durability property rather than old
syntax: establish versioned `/v1/play` as the stable `.strm` identifier, split
JSON resolution into `POST /v1/resolve`, and intentionally remove unversioned
resolve aliases and implicit provider response mappings before 1.0.
