use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::domain::{
    Delivery, DeliveryRequirements, DirectSourceMaterial, EffectSet, MediaAsset, PresentationRef,
    PresentationRequirements, RequestContext, ResourceRef, SourceLease, SourceLeaseMaterial,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PortKind {
    Resolve,
    Present,
    Render,
}

impl PortKind {
    pub const fn contract_name(self) -> &'static str {
        match self {
            Self::Resolve => "media.resolve/1",
            Self::Present => "media.present/1",
            Self::Render => "media.render/1",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PortErrorKind {
    InvalidInput,
    NotFound,
    NoMatchingImplementation,
    RequirementsUnsatisfied,
    Expired,
    UnauthorizedUpstream,
    EffectDenied,
    Overloaded,
    Unavailable,
    UpstreamFailure,
    DeadlineExceeded,
    ContractViolation,
    Misconfigured,
}

// C3 transports construct this value; C5 consumes it when applying the
// service-owned Retry-After policy.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RetryAfterDeltaSeconds(u16);

#[allow(dead_code)]
impl RetryAfterDeltaSeconds {
    pub(crate) fn new(seconds: u64) -> Option<Self> {
        u16::try_from(seconds).ok().map(Self)
    }

    pub(crate) fn value(self) -> u16 {
        self.0
    }
}

// C3 transports attach observations; C5 is the sole reader and retry owner.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TransportAttemptObservation {
    Disconnect,
    HttpStatus {
        status: u16,
        retry_after: Option<RetryAfterDeltaSeconds>,
    },
}

pub struct PortError {
    kind: PortErrorKind,
    safe_detail: Option<String>,
    private_diagnostic: Option<String>,
    attempt_observation: Option<TransportAttemptObservation>,
}

impl PortError {
    pub fn new(kind: PortErrorKind) -> Self {
        Self {
            kind,
            safe_detail: None,
            private_diagnostic: None,
            attempt_observation: None,
        }
    }

    pub fn with_safe_detail(mut self, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        self.safe_detail = Some(detail.chars().take(512).collect());
        self
    }

    pub fn with_private_diagnostic(mut self, diagnostic: impl Into<String>) -> Self {
        self.private_diagnostic = Some(diagnostic.into());
        self
    }

    pub(crate) fn with_attempt_observation(
        mut self,
        observation: TransportAttemptObservation,
    ) -> Self {
        self.attempt_observation = Some(observation);
        self
    }

    pub fn kind(&self) -> PortErrorKind {
        self.kind
    }

    pub fn safe_detail(&self) -> Option<&str> {
        self.safe_detail.as_deref()
    }

    // C5 service/logging consumes private causes without exposing them through
    // public error mapping.
    #[allow(dead_code)]
    pub(crate) fn private_diagnostic(&self) -> Option<&str> {
        self.private_diagnostic.as_deref()
    }

    // C5 service owns retry classification and consumes this C2/C3 transport
    // observation; adapters never retry themselves.
    #[allow(dead_code)]
    pub(crate) fn attempt_observation(&self) -> Option<TransportAttemptObservation> {
        self.attempt_observation
    }
}

impl fmt::Debug for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortError")
            .field("kind", &self.kind)
            .field("safe_detail", &self.safe_detail)
            .field(
                "private_diagnostic",
                &self.private_diagnostic.as_ref().map(|_| "<redacted>"),
            )
            .field(
                "attempt_observation",
                &self.attempt_observation.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(detail) = &self.safe_detail {
            write!(f, "{:?}: {detail}", self.kind)
        } else {
            write!(f, "{:?}", self.kind)
        }
    }
}

impl std::error::Error for PortError {}

#[async_trait]
pub trait Resolve: Send + Sync {
    fn required_effects(&self) -> EffectSet;

    async fn resolve(
        &self,
        resource: &ResourceRef,
        context: &RequestContext,
    ) -> Result<MediaAsset, PortError>;
}

#[async_trait]
pub trait Present: Send + Sync {
    fn required_effects(&self) -> EffectSet;

    async fn present(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<PresentationRef, PortError>;
}

/// Request-scoped source access already bound to one Registry-sealed Present
/// invocation. Implementations receive this capability after selection; the
/// semantic Present port and the public request context remain authority-free.
// C4 consumes the credential-bearing projection for RPC/builtin HLS. C3 uses
// only DirectLocatorMaterializer and cannot receive headers or credentials.
#[allow(dead_code)]
pub(crate) trait LeaseMaterializer: Send + Sync {
    fn materialize_source(
        &self,
        asset: &MediaAsset,
        lease: &SourceLease,
        requirements: &PresentationRequirements,
        requested_effects: &EffectSet,
        context: &RequestContext,
    ) -> Result<SourceLeaseMaterial, PortError>;
}

/// Least-authority projection for Direct Present: the caller can receive only
/// a proven-headerless public locator and expiry, never source credentials.
pub(crate) trait DirectLocatorMaterializer: Send + Sync {
    fn sealed_requirements(&self) -> &PresentationRequirements;

    fn materialize_direct_locator(
        &self,
        asset: &MediaAsset,
        lease: &SourceLease,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<DirectSourceMaterial, PortError>;
}

#[async_trait]
pub trait Render: Send + Sync {
    async fn render(
        &self,
        presentation: &PresentationRef,
        requirements: DeliveryRequirements,
        context: &RequestContext,
    ) -> Result<Delivery, PortError>;
}

pub fn render_required_effects() -> EffectSet {
    EffectSet::none()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn private_diagnostics_are_redacted_from_safe_formats() {
        let error = PortError::new(PortErrorKind::UpstreamFailure)
            .with_safe_detail("upstream request failed")
            .with_private_diagnostic("https://secret.example/?token=sentinel");

        assert_eq!(error.kind(), PortErrorKind::UpstreamFailure);
        assert_eq!(error.safe_detail(), Some("upstream request failed"));
        assert!(error.private_diagnostic().is_some());
        assert!(!format!("{error}").contains("sentinel"));
        assert!(!format!("{error:?}").contains("sentinel"));
    }

    #[test]
    fn render_effect_contract_is_empty() {
        assert_eq!(render_required_effects(), EffectSet::none());
    }

    #[test]
    fn typed_attempt_observation_is_private_and_redacted() {
        let retry_after = RetryAfterDeltaSeconds::new(3).expect("bounded delta seconds");
        let error = PortError::new(PortErrorKind::Unavailable).with_attempt_observation(
            TransportAttemptObservation::HttpStatus {
                status: 503,
                retry_after: Some(retry_after),
            },
        );

        assert_eq!(retry_after.value(), 3);
        assert!(matches!(
            error.attempt_observation(),
            Some(TransportAttemptObservation::HttpStatus {
                status: 503,
                retry_after: Some(value),
            }) if value.value() == 3
        ));
        assert!(!format!("{error}").contains("503"));
        assert!(!format!("{error:?}").contains("503"));
        assert!(RetryAfterDeltaSeconds::new(u64::from(u16::MAX) + 1).is_none());
    }
}
