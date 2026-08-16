use axum::{
    extract::{OriginalUri, Query, State},
    http::{header, uri::Authority, HeaderMap, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use std::collections::HashMap;
use std::sync::Arc;
use tower_http::trace::TraceLayer;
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
        .route("/resolve", get(handle_resolve))
        .route("/resolve/*target", get(handle_resolve_path))
        .layer(TraceLayer::new_for_http())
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

    info!("Received RSS request for URL: {}", url);

    // Reject non-http(s) URLs to prevent SSRF via wrapper
    if !url.starts_with("http://") && !url.starts_with("https://") {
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
            error!("Failed to fetch feed for URL '{}': {}", url, err);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to retrieve media feed: {}", err),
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

    info!("Received M3U request for URL: {}", url);

    // Reject non-http(s) URLs to prevent SSRF via wrapper
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return (
            StatusCode::BAD_REQUEST,
            "Only http/https URLs are supported",
        )
            .into_response();
    }

    let feed = match registry.fetch_feed(url).await {
        Ok(f) => f,
        Err(err) => {
            error!("Failed to fetch feed for URL '{}': {}", url, err);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to retrieve media feed: {}", err),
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

async fn handle_resolve(
    State(registry): State<Arc<ProviderRegistry>>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let url = match params.get("url") {
        Some(u) if !u.trim().is_empty() => u.trim(),
        _ => return (StatusCode::BAD_REQUEST, "Missing 'url' query parameter").into_response(),
    };

    info!("Received resolve request for URL: {}", url);

    // Reject non-http(s) URLs to prevent SSRF via wrapper
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return (
            StatusCode::BAD_REQUEST,
            "Only http/https URLs are supported",
        )
            .into_response();
    }

    resolve_target(
        registry,
        url,
        params.get("format").map(String::as_str) == Some("json"),
    )
    .await
}

async fn handle_resolve_path(
    State(registry): State<Arc<ProviderRegistry>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let url = match reconstruct_target_url(&uri) {
        Ok(url) => url,
        Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
    };

    info!("Received path resolve request for URL: {}", url);
    resolve_target(registry, &url, false).await
}

async fn resolve_target(registry: Arc<ProviderRegistry>, url: &str, return_json: bool) -> Response {
    match registry.resolve_stream(url).await {
        Ok(stream_url) => {
            let stream_url = stream_url.trim().to_string();
            let Some(stream_uri) = parse_http_url(&stream_url) else {
                error!("Provider returned a non-http(s) stream URL");
                return (
                    StatusCode::BAD_GATEWAY,
                    "Provider returned an invalid stream URL",
                )
                    .into_response();
            };

            info!(
                host = stream_uri
                    .authority()
                    .map(Authority::host)
                    .unwrap_or_default(),
                "Successfully resolved stream URL"
            );

            if return_json {
                axum::Json(serde_json::json!({ "url": stream_url })).into_response()
            } else {
                redirect_response(&stream_url)
            }
        }
        Err(ProviderError::Execution { exit_code, stderr }) => {
            error!(
                target_url = url,
                exit_code,
                stderr = %stderr,
                "Provider failed to resolve stream"
            );
            execution_error_response(exit_code).into_response()
        }
        Err(err) => {
            error!("Failed to resolve stream for URL '{}': {}", url, err);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to resolve dynamic stream: {}", err),
            )
                .into_response()
        }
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
        .strip_prefix("/resolve/")
        .ok_or("Invalid resolve path")?;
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
        let uri: Uri = "/resolve/https/www.youtube.com/watch?v=abc&list=xyz"
            .parse()
            .unwrap();

        assert_eq!(
            reconstruct_target_url(&uri),
            Ok("https://www.youtube.com/watch?v=abc&list=xyz".to_string())
        );
    }

    #[test]
    fn preserves_escaped_path_and_host_port() {
        let uri: Uri = "/resolve/https/example.com%3A8443/videos/team%2Fdemo?id=1"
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
            "/resolve/ftp/example.com/file",
            "/resolve/https//file",
            "/resolve/https/user%40example.com/file",
            "/resolve/https/example.com:bad/file",
            "/resolve/https/example.com%20bad/file",
            "/resolve/https/example%ZZ.com/file",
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
    }
}
