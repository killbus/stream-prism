use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

use crate::service::{ServiceError, ServiceErrorKind};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub problem_type: &'static str,
    pub title: &'static str,
    pub status: u16,
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
}

impl ProblemDetails {
    pub fn invalid_request(detail: &'static str) -> Self {
        Self::new(
            ServiceErrorKind::InvalidRequest,
            Some(detail.to_owned()),
            None,
        )
    }

    pub fn from_service(error: ServiceError, correlation_id: Option<String>) -> Self {
        Self::new(error.kind, error.safe_detail, correlation_id)
    }

    fn new(kind: ServiceErrorKind, detail: Option<String>, correlation_id: Option<String>) -> Self {
        let (status, code, title) = problem_contract(kind);
        Self {
            problem_type: problem_type(code),
            title,
            status,
            code,
            detail: detail.map(|value| value.chars().take(512).collect()),
            correlation_id,
        }
    }
}

impl IntoResponse for ProblemDetails {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, Json(self)).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        response
    }
}

fn problem_contract(kind: ServiceErrorKind) -> (u16, &'static str, &'static str) {
    match kind {
        ServiceErrorKind::InvalidRequest => (400, "invalid_request", "Invalid request"),
        ServiceErrorKind::ResourceNotSupported => {
            (404, "resource_not_supported", "Resource not supported")
        }
        ServiceErrorKind::RequirementsUnsatisfied => {
            (422, "requirements_unsatisfied", "Requirements unsatisfied")
        }
        ServiceErrorKind::UpstreamUnauthorized => (
            502,
            "upstream_unauthorized",
            "Upstream authorization failed",
        ),
        ServiceErrorKind::UpstreamFailure => (502, "upstream_failure", "Upstream failure"),
        ServiceErrorKind::ImplementationContractViolation => (
            502,
            "implementation_contract_violation",
            "Implementation contract violation",
        ),
        ServiceErrorKind::TemporarilyUnavailable => {
            (503, "temporarily_unavailable", "Temporarily unavailable")
        }
        ServiceErrorKind::DeploymentNotReady => {
            (503, "deployment_not_ready", "Deployment not ready")
        }
        ServiceErrorKind::DeadlineExceeded => (504, "deadline_exceeded", "Deadline exceeded"),
    }
}

fn problem_type(code: &str) -> &'static str {
    match code {
        "invalid_request" => "urn:stream-prism:problem:invalid_request",
        "resource_not_supported" => "urn:stream-prism:problem:resource_not_supported",
        "requirements_unsatisfied" => "urn:stream-prism:problem:requirements_unsatisfied",
        "upstream_unauthorized" => "urn:stream-prism:problem:upstream_unauthorized",
        "upstream_failure" => "urn:stream-prism:problem:upstream_failure",
        "implementation_contract_violation" => {
            "urn:stream-prism:problem:implementation_contract_violation"
        }
        "temporarily_unavailable" => "urn:stream-prism:problem:temporarily_unavailable",
        "deployment_not_ready" => "urn:stream-prism:problem:deployment_not_ready",
        "deadline_exceeded" => "urn:stream-prism:problem:deadline_exceeded",
        _ => "urn:stream-prism:problem:upstream_failure",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_error_table_matches_the_frozen_contract() {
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
            let problem = ProblemDetails::from_service(
                ServiceError {
                    kind,
                    safe_detail: None,
                },
                None,
            );
            assert_eq!(problem.status, status);
            assert_eq!(problem.code, code);
            assert_eq!(
                problem.problem_type,
                format!("urn:stream-prism:problem:{code}")
            );
        }
    }
}
