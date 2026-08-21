use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaFeed {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub link: String,
    pub cover_url: Option<String>,
    pub items: Vec<MediaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub pub_date: u64,         // UNIX timestamp (seconds)
    pub duration: Option<u32>, // Duration (seconds)
    pub original_url: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaRole {
    Muxed,
    Video,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSource {
    pub role: MediaRole,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaResolution {
    pub sources: Vec<MediaSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackTarget {
    pub url: String,
    pub content_type: Option<String>,
    pub expires_at: Option<String>,
}

impl PlaybackTarget {
    pub fn direct(url: String) -> Self {
        Self {
            url,
            content_type: None,
            expires_at: None,
        }
    }
}

pub fn http_url_host(value: &str) -> Option<String> {
    if value.chars().any(char::is_control) {
        return None;
    }
    let parsed = reqwest::Url::parse(value).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    Some(parsed.host_str()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::http_url_host;

    #[test]
    fn http_url_validation_rejects_credentials_and_control_characters() {
        assert_eq!(
            http_url_host("https://cdn.example/video"),
            Some("cdn.example".to_string())
        );
        assert!(http_url_host("https://user:secret@cdn.example/video").is_none());
        assert!(http_url_host("https://cdn.example/video\nset-cookie: secret").is_none());
    }
}
