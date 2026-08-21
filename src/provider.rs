use crate::config::{OutputProfile, ProviderManifest};
use crate::error::ProviderError;
use crate::mapper;
use crate::model::{MediaFeed, MediaResolution, MediaRole, PlaybackTarget};
use crate::processor::ProcessorClient;
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;
use tracing::{error, info};

const MAX_STDERR_LINE_CHARS: usize = 512;
const PROVIDER_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
// Processor requests apply their configured (at most 120 second) timeout around
// the full response read. Keep the shared client's safety timeout above that so
// it cannot turn a processor timeout into a transport-unavailable error.
const SHARED_CLIENT_SAFETY_TIMEOUT: Duration = Duration::from_secs(300);

pub struct ProviderRegistry {
    providers: Vec<(ProviderManifest, Vec<Regex>)>,
    client: reqwest::Client,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRegistry {
    pub fn new() -> Self {
        #[allow(clippy::expect_used)]
        let client = reqwest::Client::builder()
            .timeout(SHARED_CLIENT_SAFETY_TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(10)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest Client::builder should succeed");
        Self {
            providers: Vec::new(),
            client,
        }
    }

    pub fn load_from_dir<P: AsRef<Path>>(
        &mut self,
        dir: P,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = dir.as_ref();
        if !dir.exists() {
            fs::create_dir_all(dir)?;
            info!("Created providers directory at {:?}", dir);
            return Ok(());
        }

        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file()
                && (path.extension() == Some(std::ffi::OsStr::new("yaml"))
                    || path.extension() == Some(std::ffi::OsStr::new("yml")))
            {
                let file = fs::File::open(&path)?;
                match serde_yaml::from_reader::<_, ProviderManifest>(file) {
                    Ok(manifest) => {
                        info!(
                            "Loaded provider manifest: {} (version {})",
                            manifest.id, manifest.version
                        );
                        self.add_manifest(manifest)?;
                    }
                    Err(err) => {
                        error!("Failed to parse manifest file {:?}: {}", path, err);
                        return Err(err.into());
                    }
                }
            }
        }
        self.providers
            .sort_by_key(|provider| std::cmp::Reverse(provider.0.priority));
        Ok(())
    }

    pub fn add_manifest(
        &mut self,
        manifest: ProviderManifest,
    ) -> Result<(), Box<dyn std::error::Error>> {
        validate_stream_mapping(&manifest)
            .map_err(|message| std::io::Error::new(std::io::ErrorKind::InvalidData, message))?;
        let mut regexes = Vec::new();
        for pattern in &manifest.capabilities.url_patterns {
            match Regex::new(pattern) {
                Ok(regex) => regexes.push(regex),
                Err(err) => {
                    error!(
                        "Failed to compile regex '{}' in manifest '{}': {}",
                        pattern, manifest.id, err
                    );
                    return Err(err.into());
                }
            }
        }
        self.providers.push((manifest, regexes));
        self.providers
            .sort_by_key(|provider| std::cmp::Reverse(provider.0.priority));
        Ok(())
    }

    pub fn find_provider(&self, url: &str) -> Option<&ProviderManifest> {
        for (manifest, regexes) in &self.providers {
            for re in regexes {
                if re.is_match(url) {
                    return Some(manifest);
                }
            }
        }
        None
    }

    pub fn interpolate_value(val: &mut Value, target_url: &str) {
        match val {
            Value::String(s) => {
                if s.contains("{{target_url}}") {
                    *s = s.replace("{{target_url}}", target_url);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    Self::interpolate_value(item, target_url);
                }
            }
            Value::Object(obj) => {
                for (_, item) in obj {
                    Self::interpolate_value(item, target_url);
                }
            }
            _ => {}
        }
    }

    pub async fn fetch_feed(&self, url: &str) -> Result<MediaFeed, ProviderError> {
        let provider = self
            .find_provider(url)
            .ok_or_else(|| ProviderError::NotFound("No provider found".to_string()))?;

        let raw_json = self
            .invoke_action(
                &provider.actions.fetch_feed,
                &provider.endpoint,
                url,
                "fetch_feed",
            )
            .await?;
        let feed = mapper::map_feed(raw_json, provider, url).map_err(ProviderError::Mapping)?;
        Ok(feed)
    }

    pub async fn resolve_stream(&self, url: &str) -> Result<PlaybackTarget, ProviderError> {
        let provider = self
            .find_provider(url)
            .ok_or_else(|| ProviderError::NotFound("No provider found".to_string()))?;

        let raw_json = self
            .invoke_action(
                &provider.actions.resolve_stream,
                &provider.endpoint,
                url,
                "resolve_stream",
            )
            .await?;
        let resolution = mapper::map_stream(raw_json, provider).map_err(ProviderError::Mapping)?;
        match classify_resolution(&resolution)? {
            ResolutionKind::Direct => Ok(PlaybackTarget::direct(resolution.sources[0].url.clone())),
            ResolutionKind::Composite => {
                let config = provider
                    .media_processor
                    .as_ref()
                    .ok_or(ProviderError::ProcessorNotConfigured)?;
                let request_id =
                    stable_request_id(&provider.id, url, &resolution, config.output_profile);
                ProcessorClient::new(&self.client)
                    .process(config, &resolution, &request_id)
                    .await
            }
        }
    }

    async fn invoke_action(
        &self,
        action: &crate::config::ActionConfig,
        endpoint: &str,
        url: &str,
        action_name: &str,
    ) -> Result<Value, ProviderError> {
        let mut payload = action.payload.clone();
        Self::interpolate_value(&mut payload, url);

        let action_url = format!("{}{}", endpoint, action.path);
        let provider_host = crate::model::http_url_host(&action_url).unwrap_or_default();
        info!(action = action_name, provider_host = %provider_host, "Sending provider request");

        let method = reqwest::Method::from_str(&action.method)
            .map_err(|_| ProviderError::InvalidMethod(action.method.clone()))?;

        let mut req = self
            .client
            .request(method, &action_url)
            .timeout(PROVIDER_REQUEST_TIMEOUT);

        if let Some(ref headers) = action.headers {
            for (k, v) in headers {
                req = req.header(k, v);
            }
        }

        let res = req.json(&payload).send().await?;
        if !res.status().is_success() {
            let status = res.status();
            error!(
                status = status.as_u16(),
                action = action_name,
                "Provider returned error status"
            );
            return Err(ProviderError::Status(status.as_u16(), String::new()));
        }

        let raw_json: Value = res.json().await?;
        validate_response(raw_json)
    }
}

fn validate_stream_mapping(manifest: &ProviderManifest) -> Result<(), String> {
    let mapping = &manifest.response_mapping.stream;
    match (&mapping.direct_url, mapping.components.is_empty()) {
        (Some(path), true) if !path.trim().is_empty() => Ok(()),
        (None, false)
            if matches!(
                mapping.components.as_slice(),
                [first, second]
                    if !first.url.trim().is_empty()
                        && !second.url.trim().is_empty()
                        && matches!(
                            (first.role, second.role),
                            (MediaRole::Video, MediaRole::Audio)
                                | (MediaRole::Audio, MediaRole::Video)
                        )
            ) =>
        {
            Ok(())
        }
        _ => Err(format!(
            "provider '{}' stream mapping must declare one non-empty direct_url or exactly one video and one audio component",
            manifest.id
        )),
    }
}

enum ResolutionKind {
    Direct,
    Composite,
}

fn classify_resolution(resolution: &MediaResolution) -> Result<ResolutionKind, ProviderError> {
    match resolution.sources.as_slice() {
        [source] if source.role == MediaRole::Muxed => Ok(ResolutionKind::Direct),
        [first, second]
            if matches!(
                (first.role, second.role),
                (MediaRole::Video, MediaRole::Audio) | (MediaRole::Audio, MediaRole::Video)
            ) =>
        {
            Ok(ResolutionKind::Composite)
        }
        _ => Err(ProviderError::InvalidResolution(
            "expected one muxed source or one video and one audio source",
        )),
    }
}

fn stable_request_id(
    provider_id: &str,
    target_url: &str,
    resolution: &MediaResolution,
    output_profile: OutputProfile,
) -> String {
    fn hash(seed: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(seed, |value, byte| {
            value
                .wrapping_mul(1_099_511_628_211)
                .wrapping_add(byte as u64)
        })
    }

    fn add_field(state: &mut u64, value: &[u8]) {
        *state = hash(*state, (value.len() as u64).to_le_bytes());
        *state = hash(*state, value.iter().copied());
    }

    fn add_optional(state: &mut u64, value: Option<&str>) {
        match value {
            Some(value) => {
                add_field(state, &[1]);
                add_field(state, value.as_bytes());
            }
            None => add_field(state, &[0]),
        }
    }

    let mut first = 14_695_981_039_346_656_037;
    let mut second = 7_806_984_972_204_533_843;
    for state in [&mut first, &mut second] {
        add_field(state, provider_id.as_bytes());
        add_field(state, target_url.as_bytes());
        add_field(state, output_profile.protocol_name().as_bytes());
        add_field(state, &(resolution.sources.len() as u64).to_le_bytes());
        for source in &resolution.sources {
            let role = match source.role {
                MediaRole::Muxed => "muxed",
                MediaRole::Video => "video",
                MediaRole::Audio => "audio",
            };
            add_field(state, role.as_bytes());
            add_field(state, source.url.as_bytes());
            add_optional(state, source.mime_type.as_deref());
            add_optional(state, source.codec.as_deref());
            add_field(state, &(source.headers.len() as u64).to_le_bytes());
            for (name, value) in &source.headers {
                add_field(state, name.as_bytes());
                add_field(state, value.as_bytes());
            }
        }
    }
    format!("sp-{first:016x}{second:016x}")
}

fn validate_response(raw_json: Value) -> Result<Value, ProviderError> {
    let Some(exit_code) = raw_json.get("exit_code").and_then(Value::as_i64) else {
        return Ok(raw_json);
    };
    if exit_code == 0 {
        return Ok(raw_json);
    }

    let stderr: String = raw_json
        .get("stderr")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_STDERR_LINE_CHARS)
        .collect();
    error!(exit_code, "Provider execution failed");
    Err(ProviderError::Execution { exit_code, stderr })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::model::MediaSource;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn rejects_nonzero_provider_exit_and_bounds_first_stderr_line() {
        let long_line = format!("  {}  \nignored", "x".repeat(MAX_STDERR_LINE_CHARS + 20));
        let error = validate_response(json!({
            "exit_code": 1,
            "stdout": "https://cdn.example/video.mp4",
            "stderr": long_line,
        }))
        .unwrap_err();

        match error {
            ProviderError::Execution { exit_code, stderr } => {
                assert_eq!(exit_code, 1);
                assert_eq!(stderr, "x".repeat(MAX_STDERR_LINE_CHARS));
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn accepts_zero_and_missing_provider_exit_codes() {
        let successful = json!({ "exit_code": 0, "stdout": "ok" });
        let compatible = json!({ "stdout": "ok" });
        let non_numeric = json!({ "exit_code": "1", "stdout": "ok" });

        assert_eq!(validate_response(successful.clone()).unwrap(), successful);
        assert_eq!(validate_response(compatible.clone()).unwrap(), compatible);
        assert_eq!(validate_response(non_numeric.clone()).unwrap(), non_numeric);
    }

    fn source(role: MediaRole, url: &str) -> MediaSource {
        MediaSource {
            role,
            url: url.to_string(),
            mime_type: None,
            codec: None,
            headers: BTreeMap::new(),
        }
    }

    #[test]
    fn classifies_only_supported_resolution_shapes() {
        let direct = MediaResolution {
            sources: vec![source(MediaRole::Muxed, "https://cdn.example/direct")],
        };
        assert!(matches!(
            classify_resolution(&direct),
            Ok(ResolutionKind::Direct)
        ));

        let composite = MediaResolution {
            sources: vec![
                source(MediaRole::Video, "https://cdn.example/video"),
                source(MediaRole::Audio, "https://cdn.example/audio"),
            ],
        };
        assert!(matches!(
            classify_resolution(&composite),
            Ok(ResolutionKind::Composite)
        ));

        let invalid = MediaResolution {
            sources: vec![source(MediaRole::Video, "https://cdn.example/video")],
        };
        assert!(matches!(
            classify_resolution(&invalid),
            Err(ProviderError::InvalidResolution(_))
        ));
    }

    #[test]
    fn stable_request_id_is_deterministic_and_source_sensitive() {
        let first = MediaResolution {
            sources: vec![
                source(MediaRole::Video, "https://cdn.example/video?a=1"),
                source(MediaRole::Audio, "https://cdn.example/audio?a=1"),
            ],
        };
        let second = MediaResolution {
            sources: vec![
                source(MediaRole::Video, "https://cdn.example/video?a=2"),
                source(MediaRole::Audio, "https://cdn.example/audio?a=1"),
            ],
        };
        let mut metadata_changed = first.clone();
        metadata_changed.sources[0].mime_type = Some("video/mp4".to_string());
        let mut headers_changed = first.clone();
        headers_changed.sources[0]
            .headers
            .insert("Referer".to_string(), "https://media.example".to_string());

        let id = stable_request_id(
            "provider",
            "https://media.example/watch",
            &first,
            OutputProfile::HlsVod,
        );
        assert_eq!(
            id,
            stable_request_id(
                "provider",
                "https://media.example/watch",
                &first,
                OutputProfile::HlsVod,
            )
        );
        assert_ne!(
            id,
            stable_request_id(
                "provider",
                "https://media.example/watch",
                &second,
                OutputProfile::HlsVod,
            )
        );
        assert_ne!(
            id,
            stable_request_id(
                "provider",
                "https://media.example/watch",
                &first,
                OutputProfile::DashStatic,
            )
        );
        assert_ne!(
            id,
            stable_request_id(
                "provider",
                "https://media.example/watch",
                &metadata_changed,
                OutputProfile::HlsVod,
            )
        );
        assert_ne!(
            id,
            stable_request_id(
                "provider",
                "https://media.example/watch",
                &headers_changed,
                OutputProfile::HlsVod,
            )
        );
    }
}
