use axum::{
    extract::{OriginalUri, Query, State},
    http::{header, uri::Authority, HeaderMap, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{error, info};

use crate::error::ProviderError;
use crate::formatter::m3u::M3uFormatter;
use crate::formatter::rss::RssFormatter;
use crate::formatter::Formatter;
use crate::provider::ProviderRegistry;

pub fn app(registry: Arc<ProviderRegistry>) -> Router {
    Router::new()
        .route("/health", get(handle_health))
        .route("/feed/rss", get(handle_rss))
        .route("/feed/m3u", get(handle_m3u))
        .route("/v1/play/*target", get(handle_play_path))
        .route("/v1/resolve", post(handle_resolve_json))
        .with_state(registry)
}

async fn handle_health() -> impl IntoResponse {
    Json(serde_json::json!({"status": "ok"}))
}

async fn handle_rss(
    State(registry): State<Arc<ProviderRegistry>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let url = match params.get("url") {
        Some(u) if !u.trim().is_empty() => u.trim(),
        _ => return (StatusCode::BAD_REQUEST, "Missing 'url' query parameter").into_response(),
    };

    log_target_request("RSS", url);

    // Reject non-http(s) URLs to prevent SSRF via wrapper
    if crate::model::http_url_host(url).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "Only http/https URLs are supported",
        )
            .into_response();
    }

    // Fetch unified feed (I/O operation)
    let feed = match registry.fetch_feed(url).await {
        Ok(f) => f,
        Err(err) => {
            error!(
                error_kind = provider_error_kind(&err),
                "Failed to fetch media feed"
            );
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to retrieve media feed",
            )
                .into_response();
        }
    };

    // Determine host URI for enclosure redirects
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost:8080");
    let proto = if headers.get("x-forwarded-proto").is_some() {
        "https"
    } else {
        "http"
    };
    let host_uri = format!("{}://{}", proto, host);

    // Render using dynamic formatter (CPU Operation)
    let formatter = RssFormatter;
    match formatter.format(&feed, &host_uri) {
        Ok(rendered_rss) => (
            [(
                axum::http::header::CONTENT_TYPE,
                "application/xml; charset=utf-8",
            )],
            rendered_rss,
        )
            .into_response(),
        Err(err) => {
            error!("Failed to format feed to RSS: {}", err);
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("Serialization failed: {}", err),
            )
                .into_response()
        }
    }
}

async fn handle_m3u(
    State(registry): State<Arc<ProviderRegistry>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let url = match params.get("url") {
        Some(u) if !u.trim().is_empty() => u.trim(),
        _ => return (StatusCode::BAD_REQUEST, "Missing 'url' query parameter").into_response(),
    };

    log_target_request("M3U", url);

    // Reject non-http(s) URLs to prevent SSRF via wrapper
    if crate::model::http_url_host(url).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "Only http/https URLs are supported",
        )
            .into_response();
    }

    let feed = match registry.fetch_feed(url).await {
        Ok(f) => f,
        Err(err) => {
            error!(
                error_kind = provider_error_kind(&err),
                "Failed to fetch media feed"
            );
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to retrieve media feed",
            )
                .into_response();
        }
    };

    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost:8080");
    let proto = if headers.get("x-forwarded-proto").is_some() {
        "https"
    } else {
        "http"
    };
    let host_uri = format!("{}://{}", proto, host);

    let formatter = M3uFormatter;
    match formatter.format(&feed, &host_uri) {
        Ok(rendered_m3u) => (
            [(
                axum::http::header::CONTENT_TYPE,
                "audio/x-mpegurl; charset=utf-8",
            )],
            rendered_m3u,
        )
            .into_response(),
        Err(err) => {
            error!("Failed to format feed to M3U: {}", err);
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("Serialization failed: {}", err),
            )
                .into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolveRequest {
    version: String,
    url: String,
}

#[derive(Debug, Serialize)]
struct ResolveResponse {
    version: &'static str,
    playback_url: String,
}

async fn handle_resolve_json(
    State(registry): State<Arc<ProviderRegistry>>,
    Json(request): Json<ResolveRequest>,
) -> Response {
    if request.version != "1" {
        return (StatusCode::BAD_REQUEST, "Unsupported API version").into_response();
    }
    let url = request.url.trim();
    if crate::model::http_url_host(url).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            "Only valid http/https URLs are supported",
        )
            .into_response();
    }
    log_target_request("JSON resolve", url);
    resolve_target(registry, url, ResponseKind::Json).await
}

async fn handle_play_path(
    State(registry): State<Arc<ProviderRegistry>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let url = match reconstruct_target_url(&uri) {
        Ok(url) => url,
        Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
    };

    log_target_request("playback", &url);
    resolve_target(registry, &url, ResponseKind::Redirect).await
}

enum ResponseKind {
    Redirect,
    Json,
}

async fn resolve_target(
    registry: Arc<ProviderRegistry>,
    url: &str,
    response_kind: ResponseKind,
) -> Response {
    match registry.resolve_stream(url).await {
        Ok(target) => {
            let host = crate::model::http_url_host(&target.url).unwrap_or_default();
            info!(host = host, "Successfully resolved stream URL");
            match response_kind {
                ResponseKind::Json => Json(ResolveResponse {
                    version: "1",
                    playback_url: target.url,
                })
                .into_response(),
                ResponseKind::Redirect => redirect_response(&target.url),
            }
        }
        Err(ProviderError::Execution { exit_code, .. }) => {
            error!(exit_code, "Provider failed to resolve stream");
            execution_error_response(exit_code).into_response()
        }
        Err(err) => {
            error!(
                error_kind = provider_error_kind(&err),
                "Failed to resolve media target"
            );
            provider_error_response(&err).into_response()
        }
    }
}

fn provider_error_kind(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Http(_) => "provider_http",
        ProviderError::Status(_, _) => "provider_status",
        ProviderError::Execution { .. } => "provider_execution",
        ProviderError::Mapping(_) => "mapping",
        ProviderError::InvalidResolution(_) => "invalid_resolution",
        ProviderError::InvalidSourceUrl => "invalid_source_url",
        ProviderError::ProcessorNotConfigured => "processor_not_configured",
        ProviderError::InvalidProcessorConfig(_) => "invalid_processor_config",
        ProviderError::ProcessorStatus(_) => "processor_status",
        ProviderError::ProcessorUnavailable => "processor_unavailable",
        ProviderError::ProcessorTimeout => "processor_timeout",
        ProviderError::InvalidProcessorResponse(_) => "invalid_processor_response",
        ProviderError::NotFound(_) => "provider_not_found",
        ProviderError::InvalidMethod(_) => "invalid_method",
    }
}

fn provider_error_response(error: &ProviderError) -> (StatusCode, &'static str) {
    match error {
        ProviderError::Execution { exit_code, .. } => execution_error_response(*exit_code),
        ProviderError::Mapping(_)
        | ProviderError::InvalidResolution(_)
        | ProviderError::InvalidSourceUrl
        | ProviderError::ProcessorNotConfigured
        | ProviderError::InvalidProcessorResponse(_)
        | ProviderError::ProcessorStatus(502)
        | ProviderError::ProcessorStatus(400..=428 | 430..=501 | 505..=599) => {
            (StatusCode::BAD_GATEWAY, "Media resolution failed")
        }
        ProviderError::ProcessorStatus(429 | 503) | ProviderError::ProcessorUnavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Media processor unavailable",
        ),
        ProviderError::ProcessorStatus(504) | ProviderError::ProcessorTimeout => {
            (StatusCode::GATEWAY_TIMEOUT, "Media processor timed out")
        }
        ProviderError::InvalidProcessorConfig(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Media processor is misconfigured",
        ),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "Failed to resolve media"),
    }
}

fn execution_error_response(exit_code: i64) -> (StatusCode, &'static str) {
    if exit_code == -1 {
        (StatusCode::GATEWAY_TIMEOUT, "Provider execution timed out")
    } else {
        (StatusCode::BAD_GATEWAY, "Provider execution failed")
    }
}

fn redirect_response(stream_url: &str) -> Response {
    let mut response = axum::response::Redirect::temporary(stream_url).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    response
}

fn reconstruct_target_url(uri: &Uri) -> Result<String, &'static str> {
    let path = uri
        .path()
        .strip_prefix("/v1/play/")
        .ok_or("Invalid playback path")?;
    let mut segments = path.splitn(3, '/');

    let scheme = decode_segment(segments.next().unwrap_or_default())?;
    if scheme != "http" && scheme != "https" {
        return Err("Only http/https URLs are supported");
    }

    let authority = decode_segment(segments.next().unwrap_or_default())?;
    if authority.is_empty() || authority.contains('@') {
        return Err("Invalid target host");
    }
    if !is_valid_authority(&authority) {
        return Err("Invalid target host");
    }

    let mut target = format!("{}://{}", scheme, authority);
    if let Some(remaining_path) = segments.next() {
        if !has_valid_percent_encoding(remaining_path) {
            return Err("Invalid URL encoding");
        }
        target.push('/');
        target.push_str(remaining_path);
    }
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }

    if parse_http_url(&target).is_none() {
        return Err("Invalid target URL");
    }
    Ok(target)
}

fn log_target_request(action: &'static str, url: &str) {
    if let Some(host) = crate::model::http_url_host(url) {
        info!(action, target_host = %host, "Received target request");
    } else {
        info!(action, "Received invalid target request");
    }
}

fn decode_segment(segment: &str) -> Result<String, &'static str> {
    urlencoding::decode(segment)
        .map(|decoded| decoded.into_owned())
        .map_err(|_| "Invalid URL encoding")
}

fn is_valid_authority(value: &str) -> bool {
    let parsed = match value.parse::<Authority>() {
        Ok(parsed) => parsed,
        Err(_) => return false,
    };
    if parsed.host().is_empty() {
        return false;
    }

    if let Some(rest) = value.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return false;
        };
        return rest[close + 1..]
            .strip_prefix(':')
            .map_or_else(|| rest[close + 1..].is_empty(), is_valid_port);
    }

    match value.rsplit_once(':') {
        Some((host, _port)) if host.contains(':') || host.is_empty() => false,
        Some((_, port)) => is_valid_port(port),
        None => true,
    }
}

fn is_valid_port(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.parse::<u16>().is_ok()
}

fn has_valid_percent_encoding(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len()
                || !bytes[index + 1].is_ascii_hexdigit()
                || !bytes[index + 2].is_ascii_hexdigit()
            {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}

fn parse_http_url(value: &str) -> Option<Uri> {
    value.parse::<Uri>().ok().filter(|uri| {
        matches!(uri.scheme_str(), Some("http" | "https"))
            && uri
                .authority()
                .is_some_and(|authority| !authority.host().is_empty())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_target_with_raw_query() {
        let uri: Uri = "/v1/play/https/www.youtube.com/watch?v=abc&list=xyz"
            .parse()
            .unwrap();

        assert_eq!(
            reconstruct_target_url(&uri),
            Ok("https://www.youtube.com/watch?v=abc&list=xyz".to_string())
        );
    }

    #[test]
    fn preserves_escaped_path_and_host_port() {
        let uri: Uri = "/v1/play/https/example.com%3A8443/videos/team%2Fdemo?id=1"
            .parse()
            .unwrap();

        assert_eq!(
            reconstruct_target_url(&uri),
            Ok("https://example.com:8443/videos/team%2Fdemo?id=1".to_string())
        );
    }

    #[test]
    fn rejects_invalid_protocol_host_and_encoding() {
        for raw in [
            "/v1/play/ftp/example.com/file",
            "/v1/play/https//file",
            "/v1/play/https/user%40example.com/file",
            "/v1/play/https/example.com:bad/file",
            "/v1/play/https/example.com%20bad/file",
            "/v1/play/https/example%ZZ.com/file",
        ] {
            let uri: Uri = raw.parse().unwrap();
            assert!(reconstruct_target_url(&uri).is_err(), "accepted {raw}");
        }
    }

    #[test]
    fn redirect_is_temporary_and_private() {
        let response = redirect_response("https://cdn.example/video.mp4");

        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store, private"
        );
    }

    #[test]
    fn maps_provider_execution_errors_to_safe_http_responses() {
        assert_eq!(
            execution_error_response(-1),
            (StatusCode::GATEWAY_TIMEOUT, "Provider execution timed out")
        );
        assert_eq!(
            execution_error_response(1),
            (StatusCode::BAD_GATEWAY, "Provider execution failed")
        );
        assert_eq!(
            provider_error_response(&ProviderError::ProcessorStatus(429)).0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            provider_error_response(&ProviderError::ProcessorStatus(502)).0,
            StatusCode::BAD_GATEWAY
        );
        assert_eq!(
            provider_error_response(&ProviderError::ProcessorStatus(503)).0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            provider_error_response(&ProviderError::ProcessorStatus(504)).0,
            StatusCode::GATEWAY_TIMEOUT
        );
    }
}
