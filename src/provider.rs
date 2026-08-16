use crate::config::ProviderManifest;
use crate::error::ProviderError;
use crate::mapper;
use crate::model::MediaFeed;
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;
use tracing::{error, info};

const MAX_STDERR_LINE_CHARS: usize = 512;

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
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(10)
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
                        let mut regexes = Vec::new();
                        for pattern in &manifest.capabilities.url_patterns {
                            match Regex::new(pattern) {
                                Ok(re) => regexes.push(re),
                                Err(err) => {
                                    error!(
                                        "Failed to compile regex '{}' in manifest '{}': {}",
                                        pattern, manifest.id, err
                                    );
                                    return Err(err.into());
                                }
                            }
                        }
                        info!(
                            "Loaded provider manifest: {} (version {})",
                            manifest.id, manifest.version
                        );
                        self.providers.push((manifest, regexes));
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
            .ok_or_else(|| ProviderError::NotFound(format!("No provider found for {}", url)))?;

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

    pub async fn resolve_stream(&self, url: &str) -> Result<String, ProviderError> {
        let provider = self
            .find_provider(url)
            .ok_or_else(|| ProviderError::NotFound(format!("No provider found for {}", url)))?;

        let raw_json = self
            .invoke_action(
                &provider.actions.resolve_stream,
                &provider.endpoint,
                url,
                "resolve_stream",
            )
            .await?;
        let stream_url = mapper::map_stream(raw_json, provider).map_err(ProviderError::Mapping)?;
        Ok(stream_url)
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
        info!(
            "Sending {} request to provider at {}",
            action_name, action_url
        );

        let method = reqwest::Method::from_str(&action.method)
            .map_err(|_| ProviderError::InvalidMethod(action.method.clone()))?;

        let mut req = self.client.request(method, &action_url);

        if let Some(ref headers) = action.headers {
            for (k, v) in headers {
                req = req.header(k, v);
            }
        }

        let res = req.json(&payload).send().await?;
        if !res.status().is_success() {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            error!("Provider returned error status: {}. Body: {}", status, body);
            return Err(ProviderError::Status(status.as_u16(), body));
        }

        let raw_json: Value = res.json().await?;
        validate_response(raw_json)
    }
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
    error!(exit_code, stderr = %stderr, "Provider execution failed");
    Err(ProviderError::Execution { exit_code, stderr })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
