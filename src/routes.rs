use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    extract::{rejection::JsonRejection, DefaultBodyLimit, OriginalUri, State},
    http::{header, uri::Authority, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::deployment::Readiness;
use crate::domain::{
    validate_trusted_identifier, Delivery, DeliveryRequirements, PresentationGuarantees,
    PresentationRequirements, PresentationStableLifetime, PublicPresentation, RequirementLevel,
    ResourceRef,
};
use crate::error::ProblemDetails;
use crate::service::ServiceError;

const MAX_PUBLIC_REQUEST_BYTES: usize = 64 * 1024;

#[async_trait]
pub trait ApiService: Send + Sync {
    fn default_play_preset(&self) -> &str;

    fn readiness(&self) -> Readiness;

    fn metrics(&self) -> String;

    async fn present(
        &self,
        resource: ResourceRef,
        preset: String,
        requirements: Option<PresentationRequirements>,
        delivery: DeliveryRequirements,
    ) -> Result<Delivery, ServiceError>;
}

pub fn app(service: Arc<dyn ApiService>) -> Router {
    Router::new()
        .route("/v2/present", post(handle_present))
        .route("/v2/play/*target", get(handle_play))
        .route("/health/live", get(handle_live))
        .route("/health/ready", get(handle_ready))
        .route("/metrics", get(handle_metrics))
        .layer(DefaultBodyLimit::max(MAX_PUBLIC_REQUEST_BYTES))
        .with_state(service)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresentRequest {
    resource: ResourceRequest,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    requirements: Option<RequirementsRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceRequest {
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequirementsRequest {
    accepted_media_types: Vec<String>,
    finite: RequirementRequest,
    random_access: RequirementRequest,
    reconnect: RequirementRequest,
    minimum_lifetime_seconds: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequirementRequest {
    Any,
    Required,
}

impl From<RequirementRequest> for RequirementLevel {
    fn from(value: RequirementRequest) -> Self {
        match value {
            RequirementRequest::Any => Self::Any,
            RequirementRequest::Required => Self::Required,
        }
    }
}

#[derive(Debug, Serialize)]
struct PresentResponse {
    url: String,
    media_type: String,
    expires_at: Option<String>,
    guarantees: GuaranteesResponse,
}

#[derive(Debug, Serialize)]
struct GuaranteesResponse {
    finite: bool,
    random_access: bool,
    reconnect: bool,
    stable_lifetime: StableLifetimeResponse,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum StableLifetimeResponse {
    Unbounded(&'static str),
    Until { until: String },
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
}

async fn handle_present(
    State(service): State<Arc<dyn ApiService>>,
    payload: Result<Json<PresentRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(request) => request,
        Err(_) => {
            return ProblemDetails::invalid_request("The request does not match the v2 contract.")
                .into_response();
        }
    };
    let resource = match parse_resource(&request.resource.url) {
        Ok(resource) => resource,
        Err(problem) => return problem.into_response(),
    };
    if request.preset.is_some() && request.requirements.is_some() {
        return ProblemDetails::invalid_request("preset and requirements are mutually exclusive.")
            .into_response();
    }
    let preset = request
        .preset
        .unwrap_or_else(|| service.default_play_preset().to_owned());
    if validate_trusted_identifier(&preset).is_err() {
        return ProblemDetails::invalid_request("preset is invalid.").into_response();
    }
    let requirements = match request.requirements.map(parse_requirements).transpose() {
        Ok(requirements) => requirements,
        Err(problem) => return problem.into_response(),
    };

    match service
        .present(
            resource,
            preset,
            requirements,
            DeliveryRequirements::MetadataJson,
        )
        .await
    {
        Ok(Delivery::MetadataJson(presentation)) => {
            Json(PresentResponse::from(presentation)).into_response()
        }
        Ok(Delivery::TemporaryRedirect { .. }) => contract_violation().into_response(),
        Err(error) => ProblemDetails::from_service(error, None).into_response(),
    }
}

async fn handle_play(
    State(service): State<Arc<dyn ApiService>>,
    OriginalUri(uri): OriginalUri,
) -> Response {
    let resource = match reconstruct_target_url(&uri)
        .and_then(|value| ResourceRef::parse(&value).map_err(|_| "The playback target is invalid."))
    {
        Ok(resource) => resource,
        Err(detail) => return ProblemDetails::invalid_request(detail).into_response(),
    };
    match service
        .present(
            resource,
            service.default_play_preset().to_owned(),
            None,
            DeliveryRequirements::TemporaryRedirect,
        )
        .await
    {
        Ok(Delivery::TemporaryRedirect {
            url,
            status,
            cache_control,
        }) => redirect_response(&url, status, &cache_control),
        Ok(Delivery::MetadataJson(_)) => contract_violation().into_response(),
        Err(error) => ProblemDetails::from_service(error, None).into_response(),
    }
}

async fn handle_live() -> impl IntoResponse {
    Json(HealthResponse { status: "live" })
}

async fn handle_ready(State(service): State<Arc<dyn ApiService>>) -> Response {
    let readiness = service.readiness();
    (
        StatusCode::from_u16(readiness.status_code()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        Json(HealthResponse {
            status: readiness.safe_code(),
        }),
    )
        .into_response()
}

async fn handle_metrics(State(service): State<Arc<dyn ApiService>>) -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        service.metrics(),
    )
        .into_response()
}

fn parse_resource(value: &str) -> Result<ResourceRef, ProblemDetails> {
    ResourceRef::parse(value)
        .map_err(|_| ProblemDetails::invalid_request("resource.url is invalid."))
}

fn parse_requirements(
    request: RequirementsRequest,
) -> Result<PresentationRequirements, ProblemDetails> {
    PresentationRequirements::new(
        request.accepted_media_types,
        request.finite.into(),
        request.random_access.into(),
        request.reconnect.into(),
        request.minimum_lifetime_seconds,
    )
    .map_err(|_| ProblemDetails::invalid_request("requirements are invalid."))
}

impl From<PublicPresentation> for PresentResponse {
    fn from(value: PublicPresentation) -> Self {
        Self {
            url: value.url,
            media_type: value.media_type,
            expires_at: value.expires_at.map(timestamp),
            guarantees: GuaranteesResponse::from(value.guarantees),
        }
    }
}

impl From<PresentationGuarantees> for GuaranteesResponse {
    fn from(value: PresentationGuarantees) -> Self {
        Self {
            finite: value.finite,
            random_access: value.random_access,
            reconnect: value.reconnect,
            stable_lifetime: match value.stable_lifetime {
                PresentationStableLifetime::Unbounded => {
                    StableLifetimeResponse::Unbounded("unbounded")
                }
                PresentationStableLifetime::Until(until) => StableLifetimeResponse::Until {
                    until: timestamp(until),
                },
            },
        }
    }
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn contract_violation() -> ProblemDetails {
    ProblemDetails::from_service(
        ServiceError {
            kind: crate::service::ServiceErrorKind::ImplementationContractViolation,
            safe_detail: None,
        },
        None,
    )
}

fn redirect_response(url: &str, status: u16, cache_control: &str) -> Response {
    if status != StatusCode::TEMPORARY_REDIRECT.as_u16()
        || cache_control != crate::renderer::PRIVATE_NO_STORE
    {
        return contract_violation().into_response();
    }
    let Ok(location) = HeaderValue::from_str(url) else {
        return contract_violation().into_response();
    };
    let mut response = StatusCode::TEMPORARY_REDIRECT.into_response();
    response.headers_mut().insert(header::LOCATION, location);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(crate::renderer::PRIVATE_NO_STORE),
    );
    response
}

fn reconstruct_target_url(uri: &Uri) -> Result<String, &'static str> {
    let path = uri
        .path()
        .strip_prefix("/v2/play/")
        .ok_or("The playback target is invalid.")?;
    let mut segments = path.splitn(3, '/');
    let scheme = decode_segment(segments.next().unwrap_or_default())?;
    if scheme != "http" && scheme != "https" {
        return Err("The playback target scheme is invalid.");
    }
    let authority = decode_segment(segments.next().unwrap_or_default())?;
    if authority.is_empty() || authority.contains('@') || !is_valid_authority(&authority) {
        return Err("The playback target authority is invalid.");
    }

    let mut target = format!("{scheme}://{authority}");
    if let Some(remaining_path) = segments.next() {
        if !has_valid_percent_encoding(remaining_path) {
            return Err("The playback target encoding is invalid.");
        }
        target.push('/');
        target.push_str(remaining_path);
    }
    if let Some(query) = uri.query() {
        target.push('?');
        target.push_str(query);
    }
    Ok(target)
}

fn decode_segment(segment: &str) -> Result<String, &'static str> {
    urlencoding::decode(segment)
        .map(|decoded| decoded.into_owned())
        .map_err(|_| "The playback target encoding is invalid.")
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
        Some((host, _)) if host.contains(':') || host.is_empty() => false,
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

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_raw_path_and_query() {
        let uri: Uri = "/v2/play/https/example.com%3A8443/a%2Fb?id=1&id=2"
            .parse()
            .expect("valid URI");
        assert_eq!(
            reconstruct_target_url(&uri),
            Ok("https://example.com:8443/a%2Fb?id=1&id=2".into())
        );
    }

    #[test]
    fn rejects_invalid_target_components() {
        for raw in [
            "/v2/play/ftp/example.com/file",
            "/v2/play/https//file",
            "/v2/play/https/user%40example.com/file",
            "/v2/play/https/example.com:bad/file",
            "/v2/play/https/example%ZZ.com/file",
            "/v2/play/https/example.com/%ZZ",
        ] {
            let uri: Uri = raw.parse().expect("router-compatible URI");
            assert!(reconstruct_target_url(&uri).is_err(), "accepted {raw}");
        }
    }
}
