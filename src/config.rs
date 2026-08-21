use crate::model::MediaRole;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderManifest {
    pub id: String,
    pub version: String,
    pub description: Option<String>,
    pub endpoint: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
    pub capabilities: Capabilities,
    pub actions: Actions,
    pub response_mapping: ResponseMapping,
    pub media_processor: Option<MediaProcessorConfig>,
}

fn default_priority() -> i32 {
    0
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub url_patterns: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actions {
    pub fetch_feed: ActionConfig,
    pub resolve_stream: ActionConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionConfig {
    pub path: String,
    pub method: String,
    pub headers: Option<HashMap<String, String>>,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponseMapping {
    pub unpack_field: Option<String>,
    pub stream: StreamMapping,
    pub feed: FeedMapping,
    pub item: ItemMapping,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedMapping {
    pub id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub link: String,
    pub cover_url: String,
    pub items_path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemMapping {
    pub id: String,
    pub title: String,
    pub description: String,
    pub pub_date: String,
    pub duration: String,
    pub original_url: String,
    pub thumbnail_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamMapping {
    pub direct_url: Option<String>,
    #[serde(default)]
    pub components: Vec<ComponentMapping>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentMapping {
    pub role: MediaRole,
    pub url: String,
    pub mime_type: Option<String>,
    pub codec: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaProcessorConfig {
    pub endpoint: String,
    #[serde(default)]
    pub output_profile: OutputProfile,
    #[serde(default = "default_processor_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_processor_attempts")]
    pub max_attempts: u8,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

fn default_processor_timeout() -> u64 {
    15
}

fn default_processor_attempts() -> u8 {
    3
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputProfile {
    #[default]
    HlsVod,
    DashStatic,
}

impl OutputProfile {
    pub fn protocol_name(self) -> &'static str {
        match self {
            Self::HlsVod => "hls-vod",
            Self::DashStatic => "dash-static",
        }
    }

    pub fn accepts_content_type(self, value: &str) -> bool {
        let media_type = value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match self {
            Self::HlsVod => matches!(
                media_type.as_str(),
                "application/vnd.apple.mpegurl" | "application/x-mpegurl"
            ),
            Self::DashStatic => media_type == "application/dash+xml",
        }
    }
}
