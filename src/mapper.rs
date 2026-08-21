use crate::config::ProviderManifest;
use crate::model::{http_url_host, MediaFeed, MediaItem, MediaResolution, MediaSource};
use serde_json::Value;
use serde_json_path::JsonPath;
use std::str::FromStr;
use tracing::error;

const MAX_STREAM_URL_BYTES: usize = 16 * 1024;

pub fn map_feed(
    raw_json: Value,
    provider: &ProviderManifest,
    target_url: &str,
) -> Result<MediaFeed, String> {
    let unpacked_json = unpack_response(provider, raw_json);

    let feed_mapping = &provider.response_mapping.feed;

    let id = query_string(&unpacked_json, &feed_mapping.id).ok_or_else(|| {
        format!(
            "MappingError: Failed to resolve feed 'id' using path '{}'",
            feed_mapping.id
        )
    })?;

    let title = query_string(&unpacked_json, &feed_mapping.title).ok_or_else(|| {
        format!(
            "MappingError: Failed to resolve feed 'title' using path '{}'",
            feed_mapping.title
        )
    })?;

    let description = query_string(&unpacked_json, &feed_mapping.description);
    let author = query_string(&unpacked_json, &feed_mapping.author);
    let link =
        query_string(&unpacked_json, &feed_mapping.link).unwrap_or_else(|| target_url.to_string());
    let cover_url = query_string(&unpacked_json, &feed_mapping.cover_url);

    let mut items = Vec::new();
    if let Some(items_val) = query_array(&unpacked_json, &feed_mapping.items_path) {
        let item_mapping = &provider.response_mapping.item;
        for val in items_val {
            if let Some(item_id) = query_string(&val, &item_mapping.id) {
                let item_title = query_string(&val, &item_mapping.title)
                    .unwrap_or_else(|| "Untitled Episode".to_string());
                let item_description = query_string(&val, &item_mapping.description);
                let pub_date = query_number(&val, &item_mapping.pub_date).unwrap_or(0);
                let duration = query_number(&val, &item_mapping.duration).map(|d| d as u32);
                let original_url = query_string(&val, &item_mapping.original_url)
                    .unwrap_or_else(|| target_url.to_string());
                let thumbnail_url = query_string(&val, &item_mapping.thumbnail_url);

                items.push(MediaItem {
                    id: item_id,
                    title: item_title,
                    description: item_description,
                    pub_date,
                    duration,
                    original_url,
                    thumbnail_url,
                });
            }
        }
    } else {
        error!(
            "MappingWarning: No items found or items_path '{}' resolved to non-array",
            feed_mapping.items_path
        );
    }

    Ok(MediaFeed {
        id,
        title,
        description,
        author,
        link,
        cover_url,
        items,
    })
}

pub fn map_stream(raw_json: Value, provider: &ProviderManifest) -> Result<MediaResolution, String> {
    let unpacked = unpack_response(provider, raw_json);
    let mapping = &provider.response_mapping.stream;

    if mapping.direct_url.is_some() != mapping.components.is_empty() {
        return Err(
            "stream mapping must declare exactly one of direct_url or components".to_string(),
        );
    }

    let sources = if let Some(path) = &mapping.direct_url {
        let url = required_http_url(&unpacked, path, "direct_url")?;
        vec![MediaSource {
            role: crate::model::MediaRole::Muxed,
            url,
            mime_type: None,
            codec: None,
            headers: Default::default(),
        }]
    } else {
        mapping
            .components
            .iter()
            .map(|component| {
                Ok(MediaSource {
                    role: component.role,
                    url: required_http_url(&unpacked, &component.url, "component url")?,
                    mime_type: component
                        .mime_type
                        .as_deref()
                        .and_then(|path| query_string(&unpacked, path)),
                    codec: component
                        .codec
                        .as_deref()
                        .and_then(|path| query_string(&unpacked, path)),
                    headers: component.headers.clone(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?
    };

    Ok(MediaResolution { sources })
}

fn required_http_url(json: &Value, path: &str, field: &str) -> Result<String, String> {
    let value = query_string(json, path)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("failed to resolve stream {field} using path '{path}'"))?;
    if value.len() > MAX_STREAM_URL_BYTES || http_url_host(&value).is_none() {
        return Err(format!(
            "stream {field} must resolve to an HTTP(S) URL within size limits"
        ));
    }
    Ok(value)
}

fn unpack_response(provider: &ProviderManifest, raw_json: Value) -> Value {
    if let Some(ref unpack_path) = provider.response_mapping.unpack_field {
        if let Some(unpacked_str) = query_string(&raw_json, unpack_path) {
            if let Ok(parsed_json) = Value::from_str(&unpacked_str) {
                return parsed_json;
            } else {
                return Value::String(unpacked_str.trim().to_string());
            }
        }
    }
    raw_json
}

fn query_string(json: &Value, path_str: &str) -> Option<String> {
    let path = JsonPath::parse(path_str).ok()?;
    let nodes = path.query(json);
    let first_node = nodes.first()?;
    match first_node {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn query_number(json: &Value, path_str: &str) -> Option<u64> {
    let path = JsonPath::parse(path_str).ok()?;
    let nodes = path.query(json);
    let first_node = nodes.first()?;
    match first_node {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse::<u64>().ok(),
        _ => None,
    }
}

fn query_array(json: &Value, path_str: &str) -> Option<Vec<Value>> {
    let path = JsonPath::parse(path_str).ok()?;
    let nodes = path.query(json);
    let first_node = nodes.first()?;
    match first_node {
        Value::Array(arr) => Some(arr.clone()),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn get_mock_manifest() -> ProviderManifest {
        let yaml_content = r#"
id: "mock-wrapper"
version: "1.0.0"
endpoint: "http://localhost:8080"
capabilities:
  url_patterns:
    - ".*"
actions:
  fetch_feed:
    path: "/run"
    method: "POST"
    payload: {}
  resolve_stream:
    path: "/run"
    method: "POST"
    payload: {}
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
    original_url: "$.webpage_url"
    thumbnail_url: "$.thumbnail"
"#;
        serde_yaml::from_str(yaml_content).unwrap()
    }

    #[test]
    fn test_map_feed_success() {
        let manifest = get_mock_manifest();
        let yt_dlp_json = json!({
            "id": "my_channel",
            "title": "My Great Channel",
            "description": "Welcome to my channel",
            "uploader": "Creator Name",
            "webpage_url": "https://youtube.com/my_channel",
            "thumbnails": [{"url": "https://youtube.com/my_channel/cover.jpg"}],
            "entries": [
                {
                    "id": "video_abc",
                    "title": "My Awesome Video",
                    "description": "This is video description",
                    "timestamp": 1700000000,
                    "duration": 360,
                    "webpage_url": "https://youtube.com/watch?v=video_abc",
                    "thumbnail": "https://youtube.com/video_abc.jpg"
                }
            ]
        });

        // Wrapper wraps stdout in string
        let raw_wrapper_response = json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&yt_dlp_json).unwrap(),
            "stderr": ""
        });

        let feed = map_feed(
            raw_wrapper_response,
            &manifest,
            "https://youtube.com/my_channel",
        )
        .unwrap();

        assert_eq!(feed.id, "my_channel");
        assert_eq!(feed.title, "My Great Channel");
        assert_eq!(feed.description, Some("Welcome to my channel".to_string()));
        assert_eq!(feed.author, Some("Creator Name".to_string()));
        assert_eq!(feed.items.len(), 1);

        let item = &feed.items[0];
        assert_eq!(item.id, "video_abc");
        assert_eq!(item.title, "My Awesome Video");
        assert_eq!(item.pub_date, 1700000000);
        assert_eq!(item.duration, Some(360));
        assert_eq!(item.original_url, "https://youtube.com/watch?v=video_abc");
        assert_eq!(
            item.thumbnail_url,
            Some("https://youtube.com/video_abc.jpg".to_string())
        );
    }

    #[test]
    fn test_map_stream_raw_string() {
        let manifest = get_mock_manifest();
        let raw_wrapper_response = json!({
            "exit_code": 0,
            "stdout": " https://manifest.googlevideo.com/api/expire/... \n",
            "stderr": ""
        });

        let resolution = map_stream(raw_wrapper_response, &manifest).unwrap();
        assert_eq!(
            resolution.sources[0].url,
            "https://manifest.googlevideo.com/api/expire/..."
        );
    }

    #[test]
    fn test_map_feed_missing_id_returns_error() {
        let manifest = get_mock_manifest();
        // Missing 'id' field in feed — should return Err
        let raw = json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&json!({
                "title": "No ID Channel",
                "entries": []
            })).unwrap(),
            "stderr": ""
        });
        let result = map_feed(raw, &manifest, "https://example.com/no-id");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("id"));
    }

    #[test]
    fn test_map_feed_missing_entries_is_ok_but_empty() {
        // entries_path resolves to non-array or missing — should log warning but return Ok with no items
        let manifest = get_mock_manifest();
        let raw = json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&json!({
                "id": "empty_channel",
                "title": "Empty Channel",
                "description": "No videos",
                "uploader": "Someone",
                "webpage_url": "https://example.com/empty",
                "thumbnails": [{"url": "https://example.com/cover.jpg"}]
            })).unwrap(),
            "stderr": ""
        });
        // entries_path "$.entries" does not exist in the JSON — should log warning but return Ok with 0 items
        let feed = map_feed(raw, &manifest, "https://example.com/empty").unwrap();
        assert_eq!(feed.id, "empty_channel");
        assert_eq!(feed.items.len(), 0);
    }

    #[test]
    fn test_map_stream_missing_explicit_path_returns_error() {
        let manifest = get_mock_manifest();
        let raw = json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&json!({
                "not_url": "some_value"
            })).unwrap(),
            "stderr": ""
        });
        let result = map_stream(raw, &manifest);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("direct_url"));
    }

    #[test]
    fn maps_split_video_and_audio_with_metadata() {
        let yaml = r#"
id: split
version: "1"
endpoint: "http://provider"
capabilities: { url_patterns: [".*"] }
actions:
  fetch_feed: { path: "/run", method: "POST", payload: {} }
  resolve_stream: { path: "/run", method: "POST", payload: {} }
response_mapping:
  stream:
    components:
      - role: video
        url: "$.requested_formats[0].url"
        mime_type: "$.requested_formats[0].mime_type"
        codec: "$.requested_formats[0].vcodec"
        headers: { Referer: "https://trusted.example" }
      - role: audio
        url: "$.requested_formats[1].url"
        mime_type: "$.requested_formats[1].mime_type"
        codec: "$.requested_formats[1].acodec"
  feed:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    author: "$.author"
    link: "$.link"
    cover_url: "$.cover"
    items_path: "$.entries"
  item:
    id: "$.id"
    title: "$.title"
    description: "$.description"
    pub_date: "$.timestamp"
    duration: "$.duration"
    original_url: "$.url"
    thumbnail_url: "$.thumbnail"
"#;
        let manifest: ProviderManifest = serde_yaml::from_str(yaml).unwrap();
        let raw = json!({
            "requested_formats": [
                {"url": "https://cdn.example/video", "mime_type": "video/mp4", "vcodec": "avc1"},
                {"url": "https://cdn.example/audio", "mime_type": "audio/mp4", "acodec": "mp4a"}
            ]
        });
        let resolution = map_stream(raw, &manifest).unwrap();
        assert_eq!(resolution.sources.len(), 2);
        assert_eq!(resolution.sources[0].role, crate::model::MediaRole::Video);
        assert_eq!(resolution.sources[0].codec.as_deref(), Some("avc1"));
        assert_eq!(
            resolution.sources[0]
                .headers
                .get("Referer")
                .map(String::as_str),
            Some("https://trusted.example")
        );
        assert_eq!(resolution.sources[1].role, crate::model::MediaRole::Audio);
    }

    #[test]
    fn rejects_missing_component_value() {
        let yaml = r#"
id: split
version: "1"
endpoint: "http://provider"
capabilities: { url_patterns: [".*"] }
actions:
  fetch_feed: { path: "/run", method: "POST", payload: {} }
  resolve_stream: { path: "/run", method: "POST", payload: {} }
response_mapping:
  stream:
    components:
      - { role: video, url: "$.video.url" }
      - { role: audio, url: "$.audio.url" }
  feed:
    { id: "$.id", title: "$.title", description: "$.description", author: "$.author", link: "$.link", cover_url: "$.cover", items_path: "$.entries" }
  item:
    { id: "$.id", title: "$.title", description: "$.description", pub_date: "$.timestamp", duration: "$.duration", original_url: "$.url", thumbnail_url: "$.thumbnail" }
"#;
        let manifest: ProviderManifest = serde_yaml::from_str(yaml).unwrap();
        let error = map_stream(
            json!({ "video": { "url": "https://cdn.example/video" } }),
            &manifest,
        )
        .unwrap_err();
        assert!(error.contains("component url"));
    }

    #[test]
    fn rejects_unknown_stream_mapping_field() {
        let yaml = r#"
id: invalid
version: "1"
endpoint: "http://provider"
capabilities: { url_patterns: [".*"] }
actions:
  fetch_feed: { path: "/run", method: "POST", payload: {} }
  resolve_stream: { path: "/run", method: "POST", payload: {} }
response_mapping:
  stream: { direct_url: "$", legacy_fallback: "$.url" }
  feed:
    { id: "$.id", title: "$.title", description: "$.description", author: "$.author", link: "$.link", cover_url: "$.cover", items_path: "$.entries" }
  item:
    { id: "$.id", title: "$.title", description: "$.description", pub_date: "$.timestamp", duration: "$.duration", original_url: "$.url", thumbnail_url: "$.thumbnail" }
"#;
        assert!(serde_yaml::from_str::<ProviderManifest>(yaml).is_err());
    }

    #[test]
    fn rejects_non_http_stream_url() {
        let manifest = get_mock_manifest();
        let raw = json!({ "stdout": "file:///tmp/media.mp4" });
        assert!(map_stream(raw, &manifest).unwrap_err().contains("HTTP(S)"));
    }

    #[test]
    fn rejects_oversized_stream_url() {
        let manifest = get_mock_manifest();
        let raw = json!({
            "stdout": format!("https://cdn.example/{}", "x".repeat(MAX_STREAM_URL_BYTES))
        });
        assert!(map_stream(raw, &manifest)
            .unwrap_err()
            .contains("size limits"));
    }
}
