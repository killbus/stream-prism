#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use chrono::{TimeZone, Utc};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use stream_prism::{
    deployment::Readiness,
    domain::{
        Delivery, DeliveryRequirements, PresentationGuarantees, PresentationRequirements,
        PresentationStableLifetime, PublicPresentation, ResourceRef,
    },
    routes::{self, ApiService},
    service::{ServiceError, ServiceErrorKind},
};

#[derive(Clone, Debug)]
struct RecordedCall {
    url: String,
    preset: String,
    requirements: Option<PresentationRequirements>,
    delivery: DeliveryRequirements,
}

struct MockService {
    result: Result<Delivery, ServiceError>,
    readiness: Readiness,
    calls: Mutex<Vec<RecordedCall>>,
}

impl MockService {
    fn success() -> Arc<Self> {
        Arc::new(Self {
            result: Ok(Delivery::MetadataJson(public_presentation())),
            readiness: Readiness::Ready,
            calls: Mutex::new(Vec::new()),
        })
    }

    fn failure(kind: ServiceErrorKind) -> Arc<Self> {
        Arc::new(Self {
            result: Err(ServiceError {
                kind,
                safe_detail: None,
            }),
            readiness: Readiness::Ready,
            calls: Mutex::new(Vec::new()),
        })
    }

    fn not_ready() -> Arc<Self> {
        Arc::new(Self {
            result: Ok(Delivery::MetadataJson(public_presentation())),
            readiness: Readiness::NotReady,
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().expect("calls lock").clone()
    }
}

#[async_trait]
impl ApiService for MockService {
    fn default_play_preset(&self) -> &str {
        "media-server"
    }

    fn readiness(&self) -> Readiness {
        self.readiness
    }

    fn metrics(&self) -> String {
        "# TYPE stream_prism_requests_total counter\n".into()
    }

    async fn present(
        &self,
        resource: ResourceRef,
        preset: String,
        requirements: Option<PresentationRequirements>,
        delivery: DeliveryRequirements,
    ) -> Result<Delivery, ServiceError> {
        self.calls.lock().expect("calls lock").push(RecordedCall {
            url: resource.as_url().as_str().to_owned(),
            preset,
            requirements,
            delivery,
        });
        match (&self.result, delivery) {
            (Ok(Delivery::MetadataJson(value)), DeliveryRequirements::MetadataJson) => {
                Ok(Delivery::MetadataJson(value.clone()))
            }
            (Ok(Delivery::MetadataJson(value)), DeliveryRequirements::TemporaryRedirect) => {
                Ok(Delivery::TemporaryRedirect {
                    url: value.url.clone(),
                    status: 307,
                    cache_control: "no-store, private".into(),
                })
            }
            (Ok(value), _) => Ok(value.clone()),
            (Err(error), _) => Err(error.clone()),
        }
    }
}

fn public_presentation() -> PublicPresentation {
    let expires_at = Utc
        .with_ymd_and_hms(2026, 8, 21, 20, 0, 0)
        .single()
        .expect("valid timestamp");
    PublicPresentation {
        url: "https://playback.example/session/master.m3u8".into(),
        media_type: "application/vnd.apple.mpegurl".into(),
        expires_at: Some(expires_at),
        guarantees: PresentationGuarantees {
            finite: true,
            random_access: true,
            reconnect: true,
            stable_lifetime: PresentationStableLifetime::Until(expires_at),
        },
    }
}

fn test_app(service: Arc<MockService>) -> Router {
    routes::app(service)
}

fn json_request(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&body).expect("serialize body"),
        ))
        .expect("valid request")
}

async fn json_body(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("JSON response")
}

#[tokio::test]
async fn present_uses_default_preset_and_matches_frozen_response_shape() {
    let service = MockService::success();
    let response = test_app(service.clone())
        .oneshot(json_request(
            "/v2/present",
            json!({"resource":{"url":"https://www.youtube.com/watch?v=example"}}),
        ))
        .await
        .expect("route response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json_body(response).await,
        json!({
            "url":"https://playback.example/session/master.m3u8",
            "media_type":"application/vnd.apple.mpegurl",
            "expires_at":"2026-08-21T20:00:00Z",
            "guarantees":{
                "finite":true,
                "random_access":true,
                "reconnect":true,
                "stable_lifetime":{"until":"2026-08-21T20:00:00Z"}
            }
        })
    );
    let calls = service.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].preset, "media-server");
    assert!(calls[0].requirements.is_none());
    assert_eq!(calls[0].delivery, DeliveryRequirements::MetadataJson);
}

#[tokio::test]
async fn present_accepts_named_preset_or_inline_requirements() {
    let service = MockService::success();
    let app = test_app(service.clone());
    let preset = json!({
        "resource":{"url":"https://www.youtube.com/watch?v=example"},
        "preset":"direct"
    });
    let inline = json!({
        "resource":{"url":"https://www.youtube.com/watch?v=example"},
        "requirements":{
            "accepted_media_types":["video/mp4"],
            "finite":"required",
            "random_access":"any",
            "reconnect":"required",
            "minimum_lifetime_seconds":60
        }
    });
    for body in [preset, inline] {
        let response = app
            .clone()
            .oneshot(json_request("/v2/present", body))
            .await
            .expect("route response");
        assert_eq!(response.status(), StatusCode::OK);
    }

    let calls = service.calls();
    assert_eq!(calls[0].preset, "direct");
    assert!(calls[0].requirements.is_none());
    assert_eq!(calls[1].preset, "media-server");
    let requirements = calls[1].requirements.as_ref().expect("inline requirements");
    assert_eq!(requirements.accepted_media_types, ["video/mp4"]);
    assert_eq!(requirements.minimum_lifetime_seconds, 60);
}

#[tokio::test]
async fn present_rejects_unknown_fields_mutual_exclusion_and_invalid_shapes() {
    let app = test_app(MockService::success());
    let cases = [
        json!({"resource":{"url":"https://www.youtube.com/watch?v=x"},"unknown":true}),
        json!({"resource":{"url":"https://www.youtube.com/watch?v=x","extra":true}}),
        json!({
            "resource":{"url":"https://www.youtube.com/watch?v=x"},
            "preset":"media-server",
            "requirements":{
                "accepted_media_types":["video/mp4"],
                "finite":"any","random_access":"any","reconnect":"any",
                "minimum_lifetime_seconds":0
            }
        }),
        json!({"resource":{"url":"file:///etc/passwd"}}),
        json!({"resource":{"url":"https://www.youtube.com/watch?v=x"},"preset":"INVALID PRESET"}),
    ];

    for body in cases {
        let response = app
            .clone()
            .oneshot(json_request("/v2/present", body))
            .await
            .expect("route response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/problem+json"
        );
        assert_eq!(json_body(response).await["code"], "invalid_request");
    }
}

#[tokio::test]
async fn play_preserves_raw_path_query_and_returns_private_307() {
    let service = MockService::success();
    let response = test_app(service.clone())
        .oneshot(
            Request::builder()
                .uri("/v2/play/https/example.com%3A8443/a%2Fb?id=1&id=2")
                .body(Body::empty())
                .expect("valid request"),
        )
        .await
        .expect("route response");

    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        response.headers().get(header::LOCATION).unwrap(),
        "https://playback.example/session/master.m3u8"
    );
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store, private"
    );
    let calls = service.calls();
    assert_eq!(calls[0].url, "https://example.com:8443/a%2Fb?id=1&id=2");
    assert_eq!(calls[0].preset, "media-server");
    assert_eq!(calls[0].delivery, DeliveryRequirements::TemporaryRedirect);
}

#[tokio::test]
async fn play_rejects_invalid_or_disallowed_targets() {
    let app = test_app(MockService::success());
    for uri in [
        "/v2/play/ftp/example.com/file",
        "/v2/play/https//file",
        "/v2/play/https/user%40example.com/file",
        "/v2/play/https/example.com:bad/file",
        "/v2/play/https/example.com/%ZZ",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("valid request"),
            )
            .await
            .expect("route response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "URI: {uri}");
        assert_eq!(json_body(response).await["code"], "invalid_request");
    }
}

#[tokio::test]
async fn all_service_errors_use_the_frozen_problem_contract() {
    let cases = [
        (ServiceErrorKind::InvalidRequest, 400, "invalid_request"),
        (
            ServiceErrorKind::ResourceNotSupported,
            404,
            "resource_not_supported",
        ),
        (
            ServiceErrorKind::RequirementsUnsatisfied,
            422,
            "requirements_unsatisfied",
        ),
        (
            ServiceErrorKind::UpstreamUnauthorized,
            502,
            "upstream_unauthorized",
        ),
        (ServiceErrorKind::UpstreamFailure, 502, "upstream_failure"),
        (
            ServiceErrorKind::ImplementationContractViolation,
            502,
            "implementation_contract_violation",
        ),
        (
            ServiceErrorKind::TemporarilyUnavailable,
            503,
            "temporarily_unavailable",
        ),
        (
            ServiceErrorKind::DeploymentNotReady,
            503,
            "deployment_not_ready",
        ),
        (ServiceErrorKind::DeadlineExceeded, 504, "deadline_exceeded"),
    ];
    for (kind, status, code) in cases {
        let response = test_app(MockService::failure(kind))
            .oneshot(json_request(
                "/v2/present",
                json!({"resource":{"url":"https://www.youtube.com/watch?v=x"}}),
            ))
            .await
            .expect("route response");
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/problem+json"
        );
        let body = json_body(response).await;
        assert_eq!(body["code"], code);
        assert_eq!(body["type"], format!("urn:stream-prism:problem:{code}"));
    }
}

#[tokio::test]
async fn health_and_metrics_expose_only_the_v2_operational_surface() {
    let app = test_app(MockService::success());
    let live = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(live.status(), StatusCode::OK);
    assert_eq!(json_body(live).await, json!({"status":"live"}));

    let ready = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::OK);
    assert_eq!(json_body(ready).await, json!({"status":"ready"}));

    let metrics = app
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(metrics.status(), StatusCode::OK);
    assert_eq!(
        metrics.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; version=0.0.4; charset=utf-8"
    );

    let not_ready = test_app(MockService::not_ready())
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(not_ready.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json_body(not_ready).await, json!({"status":"not_ready"}));
}

#[tokio::test]
async fn every_legacy_route_is_unregistered() {
    let app = test_app(MockService::success());
    for (method, uri) in [
        ("GET", "/health"),
        ("GET", "/feed/rss?url=https://example.com"),
        ("GET", "/feed/m3u?url=https://example.com"),
        ("GET", "/v1/play/https/example.com/file"),
        ("POST", "/v1/resolve"),
        ("GET", "/resolve"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "URI: {uri}");
    }
}
