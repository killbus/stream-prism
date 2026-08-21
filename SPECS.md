# Technical Specification: StreamPrism (Dynamic Provider Protocol)

StreamPrism is a stateless, modular streaming media gateway and protocol converter written in Rust. It functions as a declarative API gateway, using a **dynamic capability and parameter negotiation protocol** to decouple core routing from specific media source scrapers.

---

## 1. Architecture Overview

StreamPrism Core has **zero compile-time knowledge** of `yt-dlp`, Bilibili APIs, or any third-party wrappers. It acts as a routing engine that loads Provider Manifests dynamically and performs runtime request and response transformations.

```
 ┌────────────────────────────────────────────────────────┐
 │ 1. Declarative Manifest Loader                         │
 │    Reads ./providers/*.yaml (e.g. ytdlp-wrapper.yaml)  │
 └──────────────────────────┬─────────────────────────────┘
                            │ (Registers URL Patterns & Mappings)
                            ▼
 ┌────────────────────────────────────────────────────────┐
 │ 2. Core Engine & Router (Axum)                         │
 │    - Dynamic URL Routing: Matches regex to Providers   │
 │    - Request Mapper: Interpolates client params        │
 └──────────────────────────┬─────────────────────────────┘
                            │ (Invokes Provider HTTP API)
                            ▼
 ┌────────────────────────────────────────────────────────┐
 │ 3. Response Transformation (JSONPath Mapper)           │
 │    - Unpacks & maps raw JSON to Unified Media Schema   │
 └──────────────────────────┬─────────────────────────────┘
                            │ (Outputs Formats)
                            ▼
 ┌────────────────────────────────────────────────────────┐
 │ 4. Output Formatters                                   │
 │    - RSS (Podcast XML) [implemented], M3U (Playlist) [implemented]; WebDAV (VFS) [planned] │
 └────────────────────────────────────────────────────────┘
```

---

## 2. Core Data Models (Unified Media Schema)

All providers' responses are dynamically transformed into a normalized internal schema before being formatted for client devices.

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFeed {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub link: String,              // Original channel web page URL
    pub cover_url: Option<String>, // Channel avatar or banner URL
    pub items: Vec<MediaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub pub_date: u64,             // UNIX timestamp (seconds)
    pub duration: Option<u32>,     // Duration (seconds)
    pub original_url: String,      // Original video/audio page URL
    pub thumbnail_url: Option<String>,
}

pub struct MediaResolution {
    pub sources: Vec<MediaSource>,
}

pub struct MediaSource {
    pub role: MediaRole, // muxed | video | audio
    pub url: String,     // HTTP(S)
    pub mime_type: Option<String>,
    pub codec: Option<String>,
    pub headers: BTreeMap<String, String>, // trusted manifest configuration
}
```

A provider resolution is either one `muxed` source (the direct path) or one
`video` plus one `audio` source (the composite path). Other shapes are rejected.

---

## 3. Dynamic Provider Manifest Specification

Each Provider is defined by a declarative manifest (`.yaml` or `.json`). The core engine loads these manifests on startup.

### 3.1 Manifest Schema Example (`ytdlp-wrapper.yaml`)

This configuration registers `ytdlp-http-wrapper` as a provider, specifying how to route requests, map request templates, and unpack/parse responses.

```yaml
id: "ytdlp-wrapper"
version: "1.0.0"
description: "Provider mapping for ytdlp-http-wrapper service"
endpoint: "http://localhost:8080" # The base URL of the provider

capabilities:
  # Regular expressions to match incoming client URLs
  url_patterns:
    - "^https?://(www\\.)?youtube\\.com/.*"
    - "^https?://(www\\.)?bilibili\\.com/.*"
    - "^https?://(www\\.)?tiktok\\.com/.*"

# Request template maps standard Core actions to Provider API requests
actions:
  fetch_feed:
    path: "/run"
    method: "POST"
    headers:
      Content-Type: "application/json"
    # Interpolates variables using double curly braces template syntax
    payload:
      args:
        - "--flat-playlist"
        - "--dump-single-json"
        - "{{target_url}}"
      timeout_seconds: "{{timeout_seconds}}"

  resolve_stream:
    path: "/run"
    method: "POST"
    headers:
      Content-Type: "application/json"
    payload:
      args:
        - "-g"
        - "-f"
        - "best[ext=mp4]/best"
        - "{{target_url}}"
      timeout_seconds: 15

# Response mappings use JSONPath to transform the raw JSON response
# into StreamPrism's Unified Media Schema
response_mapping:
  # Optional: If the provider wraps its payload in a subfield (e.g. stdout string)
  # this tells Core to unpack and deserialize it first.
  unpack_field: "$.stdout"

  # Required. There are no implicit raw-string, $.url, or
  # $.entries[0].url fallbacks.
  stream:
    direct_url: "$"

  feed:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    author: "$.uploader"
    link: "$.webpage_url"
    cover_url: "$.thumbnails[0].url"
    # JSONPath expression to locate the items array
    items_path: "$.entries"

  item:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    pub_date: "$.timestamp" # Fallback to parsing upload_date if needed
    duration: "$.duration"
    original_url: "$.url"
    thumbnail_url: "$.thumbnail"
```

---

## 4. Execution Lifecycle & Mapping Flow

When a client makes a request to `StreamPrism` (e.g., requesting a feed or playing a video):

```
Client Request (e.g. /feed/rss?url=https://youtube.com/...)
  │
  ▼
1. Route Matching: Core matches URL to Regex list in loaded Manifests.
   Matches "ytdlp-wrapper" -> endpoint "http://localhost:8080".
  │
  ▼
2. Request Transformation: Core interpolates `{{target_url}}` into 
   the POST payload mapped in the `fetch_feed` manifest action.
  │
  ▼
3. HTTP Invocation: Core executes the request to the Provider.
  │
  ▼
4. Response Unpacking: Core reads `unpack_field` JSONPath, 
   deserializes the nested string into JSON.
  │
  ▼
5. Schema Mapping: Core runs the manifest's explicit JSONPath mappings to
   construct `MediaFeed` or `MediaResolution`.
  │
  ▼
6. Response selection:
   - Feed: RSS/M3U formatter emits canonical `/v1/play` URLs.
   - One muxed source: Core returns a temporary redirect directly.
   - Video + audio: Core invokes one configured HTTP processor, validates its
     response, and redirects to the returned HLS VOD/static DASH URL.
```

---

## 5. Playback & Streaming Redirection

### 5.1 Stateless playback URL (temporary redirect)

The stable `.strm` form carries the original target URL directly in the request
path:

```text
/v1/play/https/www.youtube.com/watch?v=abc123&list=xyz
```

Core treats the first two segments as the target protocol and host, preserves
the escaped remaining path and raw query, then executes the matched provider's
`resolve_stream` action. A single muxed media URL is returned with HTTP 307 and
`Cache-Control: no-store, private`.

`POST /v1/resolve` is the separate versioned JSON integration API. It accepts
`{"version":"1","url":"https://..."}` and returns only
`{"version":"1","playback_url":"https://..."}`. Component source URLs are
never returned.

The pre-1.0 `/resolve/*`, `/resolve?url=...`, and their `?format=json` variants
are removed and return 404. Existing `.strm`, RSS, and M3U output must be
regenerated once. `/v1/play` is the durable playback identifier after this
migration.

Neither API creates a Core token, URL mapping, session, cache, or persistent
state. Because these endpoints have no application-level authentication, they
are intended for private LAN/VPN deployments or access behind a protected
reverse proxy.

### 5.2 Composite media processor

When explicit stream mappings produce one video and one audio source, the
provider must configure one `media_processor`:

```yaml
media_processor:
  endpoint: "http://media-processor:8090/v1/process"
  output_profile: "hls_vod" # or dash_static
  timeout_seconds: 15
  max_attempts: 3
  headers:
    Authorization: "Bearer deployment-secret"

response_mapping:
  unpack_field: "$.stdout"
  stream:
    components:
      - role: video
        url: "$.requested_formats[0].url"
        mime_type: "$.requested_formats[0].mime_type"
        codec: "$.requested_formats[0].vcodec"
      - role: audio
        url: "$.requested_formats[1].url"
        mime_type: "$.requested_formats[1].mime_type"
        codec: "$.requested_formats[1].acodec"
```

Core sends one versioned, provider-neutral `mux` request and redirects to the
validated HTTP(S) playback URL. Transport disconnects and HTTP
429/502/503/504 are retried before a client response begins, with bounded
attempts and the same `Idempotency-Key`; usable `Retry-After` values are
honored. Other 4xx and invalid protocol responses are not retried.

Core does not stream ffmpeg stdout, proxy media bytes, store segments, or own
processor sessions. The processor must publish reconnect-safe HLS VOD or a
static DASH MPD for seeking; muxing into a one-way live response alone does not
provide arbitrary seek. The exact request/response and conformance contract is
defined in [Media Processor Protocol v1](docs/media-processor-protocol.md).

The shipped YouTube provider remains an explicit direct mapping so the default
deployment works without a processor. Split `bestvideo+bestaudio` is opt-in via
`examples/providers/youtube-composite.yaml`. Core has no provider-specific
yt-dlp or ffmpeg logic.

### 5.3 Security and validation

- All source, processor endpoint, and playback URLs must be HTTP(S).
- Processor endpoints, profiles, headers, and credentials are trusted manifest
  configuration and cannot be selected by public request parameters.
- Logs contain only provider/processor identity, destination host, status, and
  attempt metadata. Signed query strings, cookies, authorization headers,
  component URLs, and processor secrets are forbidden.
- The processor owns source-fetch SSRF/egress policy, process supervision,
  resource limits, session lifetime, and segment cleanup.
- Core acceptance uses deterministic mock HTTP processors only. Emby for Kodi
  Next Gen validation remains a manual downstream handoff.

### 5.4 Header-dependent sources

Core does not proxy media bytes. Trusted component request headers may be
declared in `response_mapping.stream.components` and are sent inside the
processor request for the external processor to apply when it fetches those
sources. A direct source that requires client-incompatible fetch headers is not
eligible for the direct redirect path; configure a composite/processor flow or
an external media-aware proxy instead of turning Core into a media data plane.

---

## 6. WebDAV Virtual Filesystem (VFS) — [PLANNED]

> **Note**: WebDAV VFS is not yet implemented as of v0.1.0. See [Roadmap](../README.md#roadmap).

For integration with Jellyfin, Emby, and Kodi, StreamPrism runs an in-memory WebDAV server using the loaded manifests.

```
/webdav/
├── channels/
│   ├── [Channel_Name_A]/
│   │   ├── [2026-07-01] Episode Title [video_id].strm
│   │   ├── [2026-07-01] Episode Title [video_id].nfo
│   │   └── [2026-07-01] Episode Title [video_id]-poster.jpg
```
The file metadata for the dynamic `.nfo` XML and `-poster.jpg` is generated directly by querying the mapped `MediaFeed` structure, resolving files dynamically in-memory.
