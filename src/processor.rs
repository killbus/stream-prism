use crate::config::{MediaProcessorConfig, OutputProfile};
use crate::error::ProviderError;
use crate::model::{http_url_host, MediaResolution, MediaSource, PlaybackTarget};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tracing::{info, warn};

const PROTOCOL_VERSION: &str = "1";
const MAX_ATTEMPTS: u8 = 5;
const MAX_TIMEOUT_SECONDS: u64 = 120;
const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_SOURCES: usize = 8;
const MAX_URL_BYTES: usize = 16 * 1024;
const MAX_METADATA_BYTES: usize = 4 * 1024;
const MAX_REQUEST_ID_BYTES: usize = 128;
const MAX_HEADERS: usize = 32;
const MAX_HEADER_NAME_BYTES: usize = 256;
const MAX_HEADER_VALUE_BYTES: usize = 8 * 1024;
const MAX_RETRY_AFTER_SECONDS: u64 = 5;

#[derive(Debug, Serialize)]
struct ProcessorRequest<'a> {
    version: &'static str,
    request_id: &'a str,
    operation: &'static str,
    sources: &'a [MediaSource],
    output: ProcessorOutput,
}

#[derive(Debug, Serialize)]
struct ProcessorOutput {
    profile: &'static str,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessorResponse {
    version: String,
    playback_url: String,
    content_type: String,
    expires_at: Option<String>,
}

pub struct ProcessorClient<'a> {
    client: &'a reqwest::Client,
}

impl<'a> ProcessorClient<'a> {
    pub fn new(client: &'a reqwest::Client) -> Self {
        Self { client }
    }

    pub async fn process(
        &self,
        config: &MediaProcessorConfig,
        resolution: &MediaResolution,
        request_id: &str,
    ) -> Result<PlaybackTarget, ProviderError> {
        validate_config(config)?;
        validate_sources(&resolution.sources)?;

        let attempts = config.max_attempts;
        let timeout = Duration::from_secs(config.timeout_seconds);
        let endpoint_host = http_url_host(&config.endpoint).ok_or(
            ProviderError::InvalidProcessorConfig("endpoint must be HTTP(S)"),
        )?;
        let body = ProcessorRequest {
            version: PROTOCOL_VERSION,
            request_id,
            operation: "mux",
            sources: &resolution.sources,
            output: ProcessorOutput {
                profile: config.output_profile.protocol_name(),
            },
        };
        if request_id.is_empty()
            || request_id.len() > MAX_REQUEST_ID_BYTES
            || HeaderValue::try_from(request_id).is_err()
        {
            return Err(ProviderError::InvalidResolution(
                "invalid processor request id",
            ));
        }
        let body = serde_json::to_vec(&body)
            .map_err(|_| ProviderError::InvalidResolution("processor request encoding failed"))?;
        if body.len() > MAX_REQUEST_BYTES {
            return Err(ProviderError::InvalidResolution(
                "processor request exceeds size limit",
            ));
        }

        for attempt in 1..=attempts {
            let result =
                tokio::time::timeout(timeout, self.send_once(config, request_id, &body)).await;
            match result {
                Err(_) if attempt < attempts => {
                    warn!(processor_host = %endpoint_host, attempt, "Media processor timed out; retrying");
                    backoff(request_id, attempt, None).await;
                }
                Err(_) => return Err(ProviderError::ProcessorTimeout),
                Ok(Err(SendError::Transport)) if attempt < attempts => {
                    warn!(processor_host = %endpoint_host, attempt, "Media processor unavailable; retrying");
                    backoff(request_id, attempt, None).await;
                }
                Ok(Err(SendError::Transport)) => return Err(ProviderError::ProcessorUnavailable),
                Ok(Err(SendError::Status {
                    status,
                    retry_after,
                })) if is_retryable(status) && attempt < attempts => {
                    warn!(processor_host = %endpoint_host, attempt, status, "Media processor returned retryable status");
                    backoff(request_id, attempt, retry_after).await;
                }
                Ok(Err(SendError::Status { status, .. })) => {
                    return Err(ProviderError::ProcessorStatus(status));
                }
                Ok(Err(SendError::Invalid(message))) => {
                    return Err(ProviderError::InvalidProcessorResponse(message));
                }
                Ok(Ok(response)) => {
                    validate_response(config.output_profile, &response)?;
                    let playback_url = response.playback_url.trim();
                    if playback_url.len() > MAX_URL_BYTES {
                        return Err(ProviderError::InvalidProcessorResponse(
                            "playback URL exceeds size limit",
                        ));
                    }
                    let playback_host = http_url_host(playback_url).ok_or(
                        ProviderError::InvalidProcessorResponse("playback URL must be HTTP(S)"),
                    )?;
                    info!(processor_host = %endpoint_host, playback_host = %playback_host, "Media processor created playback target");
                    return Ok(PlaybackTarget {
                        url: playback_url.to_string(),
                        content_type: Some(response.content_type),
                        expires_at: response.expires_at,
                    });
                }
            }
        }

        Err(ProviderError::ProcessorUnavailable)
    }

    async fn send_once(
        &self,
        config: &MediaProcessorConfig,
        request_id: &str,
        body: &[u8],
    ) -> Result<ProcessorResponse, SendError> {
        let mut headers = HeaderMap::new();
        for (name, value) in &config.headers {
            let name = HeaderName::try_from(name.as_str())
                .map_err(|_| SendError::Invalid("invalid configured header"))?;
            let value = HeaderValue::try_from(value.as_str())
                .map_err(|_| SendError::Invalid("invalid configured header"))?;
            headers.insert(name, value);
        }
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            HeaderName::from_static("idempotency-key"),
            HeaderValue::try_from(request_id)
                .map_err(|_| SendError::Invalid("invalid processor request id"))?,
        );
        let request = self
            .client
            .post(&config.endpoint)
            .headers(headers)
            .body(body.to_vec());

        let mut response = request.send().await.map_err(|_| SendError::Transport)?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            return Err(SendError::Status {
                status,
                retry_after: parse_retry_after(response.headers().get(RETRY_AFTER)),
            });
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            return Err(SendError::Invalid("response exceeds size limit"));
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| SendError::Transport)? {
            if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(SendError::Invalid("response exceeds size limit"));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| SendError::Invalid("response is not valid protocol JSON"))
    }
}

enum SendError {
    Transport,
    Status {
        status: u16,
        retry_after: Option<Duration>,
    },
    Invalid(&'static str),
}

fn validate_config(config: &MediaProcessorConfig) -> Result<(), ProviderError> {
    if config.endpoint.len() > MAX_URL_BYTES || http_url_host(&config.endpoint).is_none() {
        return Err(ProviderError::InvalidProcessorConfig(
            "endpoint must be HTTP(S)",
        ));
    }
    if !(1..=MAX_TIMEOUT_SECONDS).contains(&config.timeout_seconds) {
        return Err(ProviderError::InvalidProcessorConfig(
            "timeout_seconds is outside protocol limits",
        ));
    }
    if !(1..=MAX_ATTEMPTS).contains(&config.max_attempts) {
        return Err(ProviderError::InvalidProcessorConfig(
            "max_attempts is outside protocol limits",
        ));
    }
    validate_headers(&config.headers)
        .map_err(|_| ProviderError::InvalidProcessorConfig("headers exceed protocol limits"))
}

fn validate_sources(sources: &[MediaSource]) -> Result<(), ProviderError> {
    if sources.is_empty() || sources.len() > MAX_SOURCES {
        return Err(ProviderError::InvalidResolution("invalid source count"));
    }
    for source in sources {
        if source.url.len() > MAX_URL_BYTES || http_url_host(&source.url).is_none() {
            return Err(ProviderError::InvalidSourceUrl);
        }
        if source
            .mime_type
            .as_ref()
            .is_some_and(|value| value.len() > MAX_METADATA_BYTES)
            || source
                .codec
                .as_ref()
                .is_some_and(|value| value.len() > MAX_METADATA_BYTES)
        {
            return Err(ProviderError::InvalidResolution(
                "source metadata exceeds protocol limits",
            ));
        }
        validate_headers(&source.headers).map_err(|_| {
            ProviderError::InvalidResolution("source headers exceed protocol limits")
        })?;
    }
    Ok(())
}

fn validate_headers(headers: &std::collections::BTreeMap<String, String>) -> Result<(), ()> {
    if headers.len() > MAX_HEADERS
        || headers.iter().any(|(name, value)| {
            name.len() > MAX_HEADER_NAME_BYTES
                || value.len() > MAX_HEADER_VALUE_BYTES
                || HeaderName::try_from(name.as_str()).is_err()
                || HeaderValue::try_from(value.as_str()).is_err()
        })
    {
        return Err(());
    }
    Ok(())
}

fn validate_response(
    profile: OutputProfile,
    response: &ProcessorResponse,
) -> Result<(), ProviderError> {
    if response.version != PROTOCOL_VERSION {
        return Err(ProviderError::InvalidProcessorResponse(
            "unsupported protocol version",
        ));
    }
    if !profile.accepts_content_type(&response.content_type) {
        return Err(ProviderError::InvalidProcessorResponse(
            "content type does not match output profile",
        ));
    }
    if let Some(value) = response.expires_at.as_ref() {
        if value.len() > 128 || chrono::DateTime::parse_from_rfc3339(value).is_err() {
            return Err(ProviderError::InvalidProcessorResponse(
                "expiry value must be RFC 3339",
            ));
        }
    }
    Ok(())
}

fn is_retryable(status: u16) -> bool {
    matches!(status, 429 | 502 | 503 | 504)
}

fn parse_retry_after(value: Option<&HeaderValue>) -> Option<Duration> {
    let value = value?.to_str().ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds.min(MAX_RETRY_AFTER_SECONDS)));
    }

    let retry_at = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&chrono::Utc);
    let seconds = (retry_at - chrono::Utc::now()).num_seconds().max(0) as u64;
    Some(Duration::from_secs(seconds.min(MAX_RETRY_AFTER_SECONDS)))
}

async fn backoff(request_id: &str, attempt: u8, retry_after: Option<Duration>) {
    let delay = retry_after.unwrap_or_else(|| {
        let base = 25_u64.saturating_mul(1_u64 << attempt.saturating_sub(1));
        let jitter = request_id.bytes().fold(attempt as u64, |hash, byte| {
            hash.wrapping_mul(33).wrapping_add(byte as u64)
        }) % 17;
        Duration::from_millis(base.saturating_add(jitter))
    });
    tokio::time::sleep(delay).await;
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::post,
        Json, Router,
    };
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::sync::Mutex;

    #[derive(Clone)]
    struct MockState {
        attempts: Arc<AtomicUsize>,
        keys: Arc<Mutex<Vec<String>>>,
        requests: Arc<Mutex<Vec<Value>>>,
        failures_before_success: usize,
        failure_status: StatusCode,
        success_body: Value,
    }

    async fn mock_processor(
        State(state): State<MockState>,
        headers: HeaderMap,
        Json(request): Json<Value>,
    ) -> Response {
        let attempt = state.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        state.keys.lock().await.push(
            headers
                .get("Idempotency-Key")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );
        state.requests.lock().await.push(request);

        if attempt <= state.failures_before_success {
            let mut response = state.failure_status.into_response();
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("0"));
            response
        } else {
            Json(state.success_body.clone()).into_response()
        }
    }

    async fn start_mock(
        failures_before_success: usize,
        failure_status: StatusCode,
        success_body: Value,
    ) -> (String, MockState) {
        let state = MockState {
            attempts: Arc::new(AtomicUsize::new(0)),
            keys: Arc::new(Mutex::new(Vec::new())),
            requests: Arc::new(Mutex::new(Vec::new())),
            failures_before_success,
            failure_status,
            success_body,
        };
        let app = Router::new()
            .route("/v1/process", post(mock_processor))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{address}/v1/process"), state)
    }

    fn config(endpoint: String) -> MediaProcessorConfig {
        MediaProcessorConfig {
            endpoint,
            output_profile: OutputProfile::HlsVod,
            timeout_seconds: 1,
            max_attempts: 3,
            headers: BTreeMap::new(),
        }
    }

    fn split_resolution() -> MediaResolution {
        MediaResolution {
            sources: vec![
                MediaSource {
                    role: crate::model::MediaRole::Video,
                    url: "https://source.example/video?signature=secret".to_string(),
                    mime_type: Some("video/mp4".to_string()),
                    codec: Some("avc1".to_string()),
                    headers: BTreeMap::new(),
                },
                MediaSource {
                    role: crate::model::MediaRole::Audio,
                    url: "https://source.example/audio?signature=secret".to_string(),
                    mime_type: Some("audio/mp4".to_string()),
                    codec: Some("mp4a".to_string()),
                    headers: BTreeMap::new(),
                },
            ],
        }
    }

    fn success_body() -> Value {
        json!({
            "version": "1",
            "playback_url": "https://processor.example/session/master.m3u8?token=secret",
            "content_type": "application/vnd.apple.mpegurl",
            "expires_at": "2026-08-21T19:30:00Z"
        })
    }

    #[tokio::test]
    async fn retries_retryable_statuses_with_stable_idempotency() {
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::GATEWAY_TIMEOUT,
        ] {
            let (endpoint, state) = start_mock(1, status, success_body()).await;
            let client = reqwest::Client::new();
            let mut processor_config = config(endpoint);
            processor_config.headers.insert(
                "Idempotency-Key".to_string(),
                "configured-override".to_string(),
            );
            processor_config
                .headers
                .insert("Content-Type".to_string(), "text/plain".to_string());
            let target = ProcessorClient::new(&client)
                .process(&processor_config, &split_resolution(), "stable-request-id")
                .await
                .unwrap();

            assert_eq!(target.url, success_body()["playback_url"]);
            assert_eq!(state.attempts.load(Ordering::SeqCst), 2);
            let keys = state.keys.lock().await;
            assert_eq!(keys.as_slice(), ["stable-request-id", "stable-request-id"]);
            drop(keys);
            let requests = state.requests.lock().await;
            assert_eq!(requests.len(), 2);
            assert!(requests.iter().all(|body| {
                body["version"] == "1"
                    && body["request_id"] == "stable-request-id"
                    && body["operation"] == "mux"
                    && body["output"]["profile"] == "hls-vod"
                    && body["sources"]
                        .as_array()
                        .is_some_and(|sources| sources.len() == 2)
            }));
        }
    }

    #[tokio::test]
    async fn does_not_retry_non_retryable_status() {
        let (endpoint, state) = start_mock(3, StatusCode::BAD_REQUEST, success_body()).await;
        let client = reqwest::Client::new();
        let result = ProcessorClient::new(&client)
            .process(&config(endpoint), &split_resolution(), "one-attempt")
            .await;

        assert!(matches!(result, Err(ProviderError::ProcessorStatus(400))));
        assert_eq!(state.attempts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn stops_after_bounded_retryable_status_attempts() {
        let (endpoint, state) =
            start_mock(3, StatusCode::SERVICE_UNAVAILABLE, success_body()).await;
        let client = reqwest::Client::new();
        let result = ProcessorClient::new(&client)
            .process(&config(endpoint), &split_resolution(), "bounded-retry")
            .await;

        assert!(matches!(result, Err(ProviderError::ProcessorStatus(503))));
        assert_eq!(state.attempts.load(Ordering::SeqCst), 3);
        let keys = state.keys.lock().await;
        assert_eq!(
            keys.as_slice(),
            ["bounded-retry", "bounded-retry", "bounded-retry"]
        );
    }

    #[tokio::test]
    async fn rejects_invalid_processor_output_without_retrying() {
        let invalid_bodies = [
            json!({
                "version": "2",
                "playback_url": "https://processor.example/master.m3u8",
                "content_type": "application/vnd.apple.mpegurl"
            }),
            json!({
                "version": "1",
                "playback_url": "file:///tmp/master.m3u8",
                "content_type": "application/vnd.apple.mpegurl"
            }),
            json!({
                "version": "1",
                "playback_url": "https://processor.example/master.m3u8",
                "content_type": "application/dash+xml"
            }),
            json!({
                "version": "1",
                "playback_url": "https://processor.example/master.m3u8",
                "content_type": "application/vnd.apple.mpegurl",
                "expires_at": "not-a-date"
            }),
        ];

        for body in invalid_bodies {
            let (endpoint, state) = start_mock(0, StatusCode::OK, body).await;
            let client = reqwest::Client::new();
            let result = ProcessorClient::new(&client)
                .process(&config(endpoint), &split_resolution(), "invalid-output")
                .await;
            assert!(matches!(
                result,
                Err(ProviderError::InvalidProcessorResponse(_))
            ));
            assert_eq!(state.attempts.load(Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn retries_transport_disconnects_until_exhausted() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let server_attempts = attempts.clone();
        tokio::spawn(async move {
            for _ in 0..3 {
                let (connection, _) = listener.accept().await.unwrap();
                server_attempts.fetch_add(1, Ordering::SeqCst);
                drop(connection);
            }
        });

        let client = reqwest::Client::new();
        let result = ProcessorClient::new(&client)
            .process(
                &config(format!("http://{address}/v1/process")),
                &split_resolution(),
                "disconnect-retry",
            )
            .await;

        assert!(matches!(result, Err(ProviderError::ProcessorUnavailable)));
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }

    async fn slow_processor() -> impl IntoResponse {
        tokio::time::sleep(Duration::from_secs(2)).await;
        Json(success_body())
    }

    #[tokio::test]
    async fn reports_processor_timeout() {
        let app = Router::new().route("/v1/process", post(slow_processor));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let mut processor_config = config(format!("http://{address}/v1/process"));
        processor_config.max_attempts = 1;

        let client = reqwest::Client::new();
        let result = ProcessorClient::new(&client)
            .process(&processor_config, &split_resolution(), "timeout")
            .await;
        assert!(matches!(result, Err(ProviderError::ProcessorTimeout)));
    }

    #[test]
    fn validates_configuration_limits_and_retry_after() {
        let mut processor_config = config("https://processor.example/v1/process".to_string());
        processor_config.max_attempts = 0;
        assert!(matches!(
            validate_config(&processor_config),
            Err(ProviderError::InvalidProcessorConfig(_))
        ));
        processor_config.max_attempts = 3;
        processor_config.timeout_seconds = MAX_TIMEOUT_SECONDS + 1;
        assert!(matches!(
            validate_config(&processor_config),
            Err(ProviderError::InvalidProcessorConfig(_))
        ));
        assert_eq!(
            parse_retry_after(Some(&HeaderValue::from_static("2"))),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            parse_retry_after(Some(&HeaderValue::from_static("999"))),
            Some(Duration::from_secs(MAX_RETRY_AFTER_SECONDS))
        );
        assert_eq!(
            parse_retry_after(Some(&HeaderValue::from_static("invalid"))),
            None
        );

        let mut resolution = split_resolution();
        resolution.sources[0].codec = Some("x".repeat(MAX_METADATA_BYTES + 1));
        assert!(matches!(
            validate_sources(&resolution.sources),
            Err(ProviderError::InvalidResolution(_))
        ));
    }
}
