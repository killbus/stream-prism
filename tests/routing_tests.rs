#![allow(clippy::expect_used, clippy::unwrap_used)]

use axum::{
    body::Body,
    extract::State,
    http::{header, Request, StatusCode},
    routing::post,
    Json, Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;

use stream_prism::config::ProviderManifest;
use stream_prism::provider::ProviderRegistry;
use stream_prism::routes;

fn setup_test_app() -> Router {
    routes::app(Arc::new(ProviderRegistry::new()))
}

async fn mock_provider(Json(request): Json<Value>) -> Json<Value> {
    let stdout = if request["kind"] == "feed" {
        serde_json::to_string(&json!({
            "id": "channel",
            "title": "Channel",
            "description": "Test feed",
            "author": "Creator",
            "link": "https://media.test/channel",
            "cover": "https://media.test/cover.jpg",
            "entries": [{
                "id": "episode",
                "title": "Episode",
                "description": "Test episode",
                "timestamp": 1_700_000_000,
                "duration": 60,
                "url": "https://media.test/watch?v=episode",
                "thumbnail": "https://media.test/thumb.jpg"
            }]
        }))
        .unwrap()
    } else {
        "https://cdn.example/video.mp4?token=secret".to_string()
    };

    Json(json!({"exit_code": 0, "stdout": stdout, "stderr": ""}))
}

async fn setup_mock_provider_app() -> Router {
    let provider_app = Router::new().route("/run", post(mock_provider));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, provider_app).await;
    });

    let yaml = r#"
id: mock
version: "1"
endpoint: "http://placeholder"
capabilities:
  url_patterns: ["^https?://media\\.test/.*"]
actions:
  fetch_feed:
    path: "/run"
    method: "POST"
    payload: { kind: "feed", target: "{{target_url}}" }
  resolve_stream:
    path: "/run"
    method: "POST"
    payload: { kind: "stream", target: "{{target_url}}" }
response_mapping:
  unpack_field: "$.stdout"
  stream:
    direct_url: "$"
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
    let mut manifest: ProviderManifest = serde_yaml::from_str(yaml).unwrap();
    manifest.endpoint = format!("http://{address}");
    let mut registry = ProviderRegistry::new();
    registry.add_manifest(manifest).unwrap();
    routes::app(Arc::new(registry))
}

async fn mock_split_provider() -> Json<Value> {
    Json(json!({
        "exit_code": 0,
        "stdout": serde_json::to_string(&json!({
            "requested_formats": [
                {"url": "https://cdn.example/video", "mime_type": "video/mp4", "vcodec": "avc1"},
                {"url": "https://cdn.example/audio", "mime_type": "audio/mp4", "acodec": "mp4a"}
            ]
        }))
        .unwrap(),
        "stderr": ""
    }))
}

async fn mock_media_processor(
    State(attempts): State<Arc<AtomicUsize>>,
    Json(request): Json<Value>,
) -> Json<Value> {
    attempts.fetch_add(1, Ordering::SeqCst);
    assert_eq!(request["version"], "1");
    assert_eq!(request["operation"], "mux");
    assert_eq!(request["sources"].as_array().unwrap().len(), 2);
    Json(json!({
        "version": "1",
        "playback_url": "https://processor.example/session/master.m3u8",
        "content_type": "application/vnd.apple.mpegurl",
        "expires_at": "2026-08-21T19:30:00Z"
    }))
}

async fn setup_composite_app(with_processor: bool) -> (Router, Arc<AtomicUsize>) {
    let provider_app = Router::new().route("/run", post(mock_split_provider));
    let provider_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider_address = provider_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(provider_listener, provider_app).await;
    });

    let attempts = Arc::new(AtomicUsize::new(0));
    let processor_app = Router::new()
        .route("/v1/process", post(mock_media_processor))
        .with_state(attempts.clone());
    let processor_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let processor_address = processor_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(processor_listener, processor_app).await;
    });

    let yaml = r#"
id: composite
version: "1"
endpoint: "http://placeholder"
capabilities: { url_patterns: ["^https?://split\\.test/.*"] }
actions:
  fetch_feed: { path: "/run", method: "POST", payload: {} }
  resolve_stream: { path: "/run", method: "POST", payload: {} }
media_processor:
  endpoint: "http://processor-placeholder/v1/process"
  output_profile: "hls_vod"
  timeout_seconds: 1
  max_attempts: 2
response_mapping:
  unpack_field: "$.stdout"
  stream:
    components:
      - { role: video, url: "$.requested_formats[0].url", mime_type: "$.requested_formats[0].mime_type", codec: "$.requested_formats[0].vcodec" }
      - { role: audio, url: "$.requested_formats[1].url", mime_type: "$.requested_formats[1].mime_type", codec: "$.requested_formats[1].acodec" }
  feed:
    { id: "$.id", title: "$.title", description: "$.description", author: "$.author", link: "$.link", cover_url: "$.cover", items_path: "$.entries" }
  item:
    { id: "$.id", title: "$.title", description: "$.description", pub_date: "$.timestamp", duration: "$.duration", original_url: "$.url", thumbnail_url: "$.thumbnail" }
"#;
    let mut manifest: ProviderManifest = serde_yaml::from_str(yaml).unwrap();
    manifest.endpoint = format!("http://{provider_address}");
    if let Some(processor) = manifest.media_processor.as_mut() {
        processor.endpoint = format!("http://{processor_address}/v1/process");
    }
    if !with_processor {
        manifest.media_processor = None;
    }
    let mut registry = ProviderRegistry::new();
    registry.add_manifest(manifest).unwrap();
    (routes::app(Arc::new(registry)), attempts)
}

#[tokio::test]
async fn feed_routes_require_a_url() {
    let app = setup_test_app();
    for uri in ["/feed/rss", "/feed/rss?url=", "/feed/m3u"] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "URI: {uri}");
    }
}

#[tokio::test]
async fn unversioned_resolve_contracts_are_removed() {
    let app = setup_test_app();
    for uri in [
        "/resolve",
        "/resolve?format=json",
        "/resolve?url=https%3A%2F%2Fmedia.test%2Fwatch",
        "/resolve/https/media.test/watch?v=episode",
        "/resolve/https/media.test/watch?format=json",
        "/resolve?url=https%3A%2F%2Fmedia.test%2Fwatch&format=json",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "URI: {uri}");
    }
}

#[tokio::test]
async fn v1_play_reaches_provider_lookup() {
    let response = setup_test_app()
        .oneshot(
            Request::builder()
                .uri("/v1/play/https/www.youtube.com/watch?v=abc&list=xyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn v1_play_rejects_invalid_target() {
    let app = setup_test_app();
    for uri in [
        "/v1/play/ftp/example.com/file",
        "/v1/play/https//file",
        "/v1/play/https/user%40example.com/file",
        "/v1/play/https/example.com:bad/file",
        "/v1/play/https/example%ZZ.com/file",
        "/v1/play/https/example.com/%ZZ",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "URI: {uri}");
    }
}

#[tokio::test]
async fn v1_resolve_validates_version_and_url() {
    let app = setup_test_app();
    for body in [
        json!({"version": "2", "url": "https://media.test/watch"}),
        json!({"version": "1", "url": "file:///etc/passwd"}),
        json!({"version": "1", "url": "https://user:secret@media.test/watch"}),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post("/v1/resolve")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn direct_playback_redirects_and_json_exposes_only_final_url() {
    let app = setup_mock_provider_app().await;
    let response = app
        .clone()
        .oneshot(
            Request::get("/v1/play/https/media.test/watch?v=episode")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response.headers().get(header::LOCATION).unwrap(),
        "https://cdn.example/video.mp4?token=secret"
    );
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store, private"
    );

    let response = app
        .oneshot(
            Request::post("/v1/resolve")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"version": "1", "url": "https://media.test/watch?v=episode"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body,
        json!({
            "version": "1",
            "playback_url": "https://cdn.example/video.mp4?token=secret"
        })
    );
}

#[tokio::test]
async fn composite_playback_invokes_one_processor_and_redirects() {
    let (app, attempts) = setup_composite_app(true).await;
    let response = app
        .oneshot(
            Request::get("/v1/play/https/split.test/watch?v=episode")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response.headers().get(header::LOCATION).unwrap(),
        "https://processor.example/session/master.m3u8"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn composite_json_returns_only_final_playback_url() {
    let (app, attempts) = setup_composite_app(true).await;
    let response = app
        .oneshot(
            Request::post("/v1/resolve")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"version": "1", "url": "https://split.test/watch?v=episode"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body,
        json!({
            "version": "1",
            "playback_url": "https://processor.example/session/master.m3u8"
        })
    );
    assert!(!body.to_string().contains("cdn.example"));
}

#[tokio::test]
async fn composite_without_processor_returns_safe_bad_gateway() {
    let (app, attempts) = setup_composite_app(false).await;
    let response = app
        .oneshot(
            Request::get("/v1/play/https/split.test/watch?v=episode")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(bytes.to_vec()).unwrap();
    assert_eq!(body, "Media resolution failed");
    assert!(!body.contains("cdn.example"));
}

#[tokio::test]
async fn rss_and_m3u_emit_only_v1_play_urls() {
    let app = setup_mock_provider_app().await;
    for uri in [
        "/feed/rss?url=https://media.test/channel",
        "/feed/m3u?url=https://media.test/channel",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(uri)
                    .header(header::HOST, "stream-prism.test")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("http://stream-prism.test/v1/play/https/media.test/watch?v=episode"));
        assert!(!body.contains("/resolve"));
    }
}

#[test]
fn youtube_default_remains_direct_and_processor_independent() {
    let mut registry = ProviderRegistry::new();
    registry.load_from_dir("./providers").unwrap();

    let target_url = "https://www.youtube.com/watch?v=dngiI-xU5Z8";
    let provider = registry
        .find_provider(target_url)
        .expect("Should find youtube provider");
    assert!(provider.media_processor.is_none());
    assert_eq!(
        provider.response_mapping.stream.direct_url.as_deref(),
        Some("$")
    );

    let mut resolve_payload = provider.actions.resolve_stream.payload.clone();
    ProviderRegistry::interpolate_value(&mut resolve_payload, target_url);
    let args: Vec<&str> = resolve_payload["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(
        args,
        [
            "--cookies",
            "/data/yt.txt",
            "-g",
            "-f",
            "best[ext=mp4]/best",
            target_url,
        ]
    );
}

#[tokio::test]
async fn health_endpoint_is_available() {
    let response = setup_test_app()
        .oneshot(Request::get("/health").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn feed_routes_reject_non_http_urls() {
    let app = setup_test_app();
    for uri in [
        "/feed/rss?url=file:///etc/passwd",
        "/feed/m3u?url=ftp://malicious.test/file",
    ] {
        let response = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
}
