# StreamPrism

StreamPrism (流光三棱镜) is a stateless streaming media gateway and protocol converter written in Rust.

It is designed under the **"Prism Metaphor"**: it takes a single, raw streaming source (like a YouTube/Bilibili channel or video URL) as the input "light beam", and refracts it into standard protocol feeds (currently RSS/Podcast XML; M3U and WebDAV are planned - see [Roadmap](#roadmap)) without saving any media bytes to local disk.

```
                  ┌──────────────┐
                  │ Input Source │ (YouTube / Bilibili / RSS / Local)
                  └──────┬───────┘
                         │ (Incoming URL)
                         ▼
                ╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲
               ╱                  ╲
              ╱    StreamPrism     ╲  (Declarative Core Engine)
             ╱                      ╲
            ╱╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╱╲╲
               │               │
               │ (RSS)         │ (M3U)
               ▼               ▼
          ┌────────┐     ┌──────────┐
          │Podcast │     │ IPTV /   │
          │ Reader │     │ VLC      │
          └────────┘     └──────────┘

  Planned: WebDAV VFS (see Roadmap).
```

## Key Features

- **Stateless Core & Zero Media Bandwidth**: Core resolves control-plane metadata and returns temporary redirects. It does not proxy media bytes, store segments, or own playback sessions. Direct muxed sources need no processor; split video/audio can be handed to one configured HTTP media processor.
- **Dynamic Provider Manifests (Decoupled Core)**: Core engine loads JSON/YAML provider specifications on startup to register URL matchers, request parameters, and response mappings, remaining agnostic of specific media platforms or scraper tools.
- **JSONPath Response Transformation**: Automatically maps custom JSON payloads from scraper services (like `ytdlp-http-wrapper` or native APIs) into a Unified Media Schema.
- **Multi-Protocol Outputs**:
  - **RSS/Podcast Feeds**: Podcast-compliant XML feeds for Miniflux and mobile podcast apps.
  - **M3U Playlists**: Playlists compatible with Apple TV Infuse, VLC, or IPTV players.

## Quick Start

### 1. Configure a Provider (`providers/ytdlp.yaml`)
To plug `ytdlp-http-wrapper` into StreamPrism, place a manifest file in the `providers` directory:

```yaml
id: "ytdlp-wrapper"
version: "1.0.0"
endpoint: "http://localhost:8080"
capabilities:
  url_patterns:
    - "^https?://(www\\.)?youtube\\.com/.*"
actions:
  fetch_feed:
    path: "/run"
    method: "POST"
    payload:
      args: ["--flat-playlist", "--dump-single-json", "{{target_url}}"]
  resolve_stream:
    path: "/run"
    method: "POST"
    payload:
      args: ["-g", "-f", "best[ext=mp4]/best", "{{target_url}}"]
response_mapping:
  unpack_field: "$.stdout"
  stream:
    direct_url: "$"
  feed:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    author: "$.uploader"
    link: "$.webpage_url"
    cover_url: "$.thumbnails[0].url"
    items_path: "$.entries"
  item:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    pub_date: "$.timestamp"
    duration: "$.duration"
    original_url: "$.url"
    thumbnail_url: "$.thumbnail"
```

### 2. Run with Docker Compose
StreamPrism runs alongside any configured provider (e.g. `ytdlp-http-wrapper`):

```yaml
version: '3.8'

services:
  ytdlp-wrapper:
    image: ghcr.io/killbus/ytdlp-http-wrapper:latest
    container_name: ytdlp-wrapper
    expose:
      - "8080"
    environment:
      - HOST=0.0.0.0
      - PORT=8080
    restart: unless-stopped

  stream-prism:
    image: ghcr.io/killbus/stream-prism:latest
    container_name: stream-prism
    ports:
      - "8080:8080"
    volumes:
      - ./providers:/app/providers
    environment:
      - RUST_LOG=info
      - WEB_HOST=0.0.0.0
      - WEB_PORT=8080
    depends_on:
      - ytdlp-wrapper
    restart: unless-stopped
```

### 3. Subscribe to Feeds

#### RSS/Podcast Feed (Miniflux / NetNewsWire)
```http
http://localhost:8080/feed/rss?url=https://www.youtube.com/watch?v=dQw4w9WgXcQ
```

#### M3U Playlist (VLC / Apple TV Infuse)
```http
http://localhost:8080/feed/m3u?url=https://www.youtube.com/@GoogleDeepMind
```

#### Stateless `.strm` Playback

Put one Resin-like playback URL in each `.strm` file. The target protocol,
host, escaped path, and raw query are carried directly in the URL; StreamPrism
stores no URL mapping or session state.

```text
http://localhost:8080/v1/play/https/www.youtube.com/watch?v=dQw4w9WgXcQ
```

`GET /v1/play/{scheme}/{host}/{path...}` is the stable playback identifier.
Core resolves the provider response and returns `307 Temporary Redirect` with
`Cache-Control: no-store, private`:

- One `muxed` HTTP(S) source redirects directly without a media processor.
- One `video` plus one `audio` source makes one idempotent request to the
  provider's configured HTTP media processor, then redirects to its HLS VOD or
  static DASH playback URL.
- Core never exposes component URLs in its JSON response and never owns media
  bytes, manifests, segments, or processor session state.

The separate diagnostic/integration endpoint is `POST /v1/resolve`:

```http
POST /v1/resolve
Content-Type: application/json

{"version":"1","url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ"}
```

```json
{"version":"1","playback_url":"https://cdn.example/video.mp4"}
```

The unversioned `/resolve/*`, `/resolve?url=...`, and their `?format=json`
variants were intentionally removed before 1.0 and return 404. Regenerate
existing `.strm`, RSS, and M3U output once to adopt `/v1/play`.

### Split video/audio processing

Every manifest must explicitly declare `response_mapping.stream`; Core does
not guess raw strings, `$.url`, or `$.entries[0].url`. The shipped YouTube
manifest stays direct-only so a default deployment does not require a
processor. To opt into `bestvideo+bestaudio`, start from
[`examples/providers/youtube-composite.yaml`](examples/providers/youtube-composite.yaml).

The processor is a separate deployable HTTP service. StreamPrism retries
transport disconnects and HTTP 429/502/503/504 only before replying to the
client, with a bounded attempt count and the same `Idempotency-Key`. A plain
live mux stream is not sufficient for arbitrary seeking: the processor must
publish a reconnect-safe HLS VOD playlist or static DASH MPD with stable
segments and a documented lifetime. See
[`docs/media-processor-protocol.md`](docs/media-processor-protocol.md).

Processor endpoints and credentials are trusted deployment configuration, not
request parameters. Logs include hosts and status/attempt metadata only; they
must not contain signed URL query strings, cookies, authorization headers, or
processor secrets. Expose these unauthenticated endpoints only on a private
LAN/VPN or behind an authenticated reverse proxy.

Emby for Kodi Next Gen is the intended manual compatibility handoff, but Emby
and Kodi are not installed or claimed by the automated Core acceptance suite.

## Roadmap

The following features are planned but not yet implemented (as of v0.1.0):

- **WebDAV Virtual Filesystem (VFS)**: Mount virtual directories of `.strm` stream files, `.nfo` metadata sheets, and poster images into Jellyfin/Emby/Kodi (see [SPECS §6](SPECS.md#6-webdav-virtual-filesystem-vfs) for the design).
- **Media processor service**: A separately deployed ffmpeg or ffmpeg-over-ip adapter that implements the documented HLS VOD/static DASH contract. Core deliberately does not bundle it.
- **Built-in Response Cache**: In-memory TTL cache + ETag/304 support to reduce redundant provider calls (future direction beyond v0.1.0 scope).

### Known Limitations

- No response cache — every feed refresh re-runs the provider. Suited for single-user / low-subscriber self-hosting; for multi-subscriber deployments, place a caching reverse proxy (nginx/varnish) in front.
- No built-in metrics endpoint.
- Single-instance design; horizontal scale-out requires manual deployment setup.

## Technical Specifications

For details on the architecture design, plugin schema definitions, and internal routing structures, see [SPECS.md](SPECS.md).
