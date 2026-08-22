use std::collections::BTreeSet;
use std::fmt;

use async_trait::async_trait;
use chrono::Utc;
use url::{Host, Url};

use crate::domain::{
    Delivery, DeliveryRequirements, PresentationRef, PublicPresentation, RequestContext,
    MAX_URL_BYTES,
};
use crate::ports::{PortError, PortErrorKind, Render};
use crate::registry::{DescriptorKey, HostingBinding, ImplementationDescriptor, RegistrySnapshot};

pub const TEMPORARY_REDIRECT_STATUS: u16 = 307;
pub const PRIVATE_NO_STORE: &str = "no-store, private";
pub const SAFE_RENDERER_BUILTIN_ENTRYPOINT: &str = "renderer.safe.v1";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RendererConfigError {
    InvalidPlaybackOrigin,
}

impl fmt::Display for RendererConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid renderer playback origin")
    }
}

impl std::error::Error for RendererConfigError {}

#[derive(Clone)]
pub struct SafeRenderer {
    allowed_playback_origins: BTreeSet<String>,
}

impl fmt::Debug for SafeRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SafeRenderer")
            .field(
                "allowed_playback_origin_count",
                &self.allowed_playback_origins.len(),
            )
            .finish()
    }
}

impl SafeRenderer {
    #[cfg(test)]
    pub(crate) fn for_test(
        allowed_playback_origins: BTreeSet<String>,
    ) -> Result<Self, RendererConfigError> {
        Self::new(allowed_playback_origins)
    }

    pub(crate) fn validate_snapshot_compatibility(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: &BTreeSet<String>,
    ) -> Result<(), RendererConfigError> {
        Self::validate_snapshot_descriptor(registry, descriptor)?;
        Self::new(allowed_playback_origins.clone()).map(|_| ())
    }

    pub(crate) fn from_snapshot(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: BTreeSet<String>,
    ) -> Result<Self, RendererConfigError> {
        Self::validate_snapshot_descriptor(registry, descriptor)?;
        Self::new(allowed_playback_origins)
    }

    fn validate_snapshot_descriptor(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
    ) -> Result<(), RendererConfigError> {
        let implementation = registry
            .descriptor(descriptor)
            .ok_or(RendererConfigError::InvalidPlaybackOrigin)?;
        let ImplementationDescriptor::Render(render) = implementation else {
            return Err(RendererConfigError::InvalidPlaybackOrigin);
        };
        if render.common.key() != *descriptor
            || !render.common.required_effects.is_empty()
            || !render
                .delivery_kinds
                .contains(&DeliveryRequirements::MetadataJson)
            || !render
                .delivery_kinds
                .contains(&DeliveryRequirements::TemporaryRedirect)
            || !matches!(
                registry.binding(descriptor).map(|value| &value.hosting),
                Some(HostingBinding::Builtin { entrypoint })
                    if entrypoint == SAFE_RENDERER_BUILTIN_ENTRYPOINT
            )
        {
            return Err(RendererConfigError::InvalidPlaybackOrigin);
        }
        let binding = registry
            .binding(descriptor)
            .ok_or(RendererConfigError::InvalidPlaybackOrigin)?;
        if !binding.effect_grants.is_empty() {
            return Err(RendererConfigError::InvalidPlaybackOrigin);
        }
        Ok(())
    }

    fn new(allowed_playback_origins: BTreeSet<String>) -> Result<Self, RendererConfigError> {
        let allowed_playback_origins = allowed_playback_origins
            .into_iter()
            .map(|origin| {
                normalize_origin(&origin).map_err(|_| RendererConfigError::InvalidPlaybackOrigin)
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        if allowed_playback_origins.is_empty() {
            return Err(RendererConfigError::InvalidPlaybackOrigin);
        }
        Ok(Self {
            allowed_playback_origins,
        })
    }

    fn public_presentation(
        &self,
        presentation: &PresentationRef,
        context: &RequestContext,
    ) -> Result<PublicPresentation, PortError> {
        let now = Utc::now();
        if !context.has_time_remaining(now) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        if presentation
            .expires_at
            .is_some_and(|expires_at| expires_at <= now)
        {
            return Err(PortError::new(PortErrorKind::Expired));
        }
        let material = context
            .vault
            .presentation(&presentation.locator)
            .ok_or_else(|| contract_error("presentation lease is not in the request vault"))?;
        if !material.headers.is_empty() {
            return Err(contract_error("public presentation requires headers"));
        }
        if material.expires_at != presentation.expires_at {
            return Err(contract_error("presentation lease expiry is inconsistent"));
        }
        validate_playback_url(&material.url, &self.allowed_playback_origins)?;

        Ok(PublicPresentation {
            url: material.url.to_string(),
            media_type: presentation.media_type.clone(),
            expires_at: presentation.expires_at,
            guarantees: presentation.guarantees.clone(),
        })
    }
}

#[async_trait]
impl Render for SafeRenderer {
    async fn render(
        &self,
        presentation: &PresentationRef,
        requirements: DeliveryRequirements,
        context: &RequestContext,
    ) -> Result<Delivery, PortError> {
        let public = self.public_presentation(presentation, context)?;
        match requirements {
            DeliveryRequirements::MetadataJson => Ok(Delivery::MetadataJson(public)),
            DeliveryRequirements::TemporaryRedirect => Ok(Delivery::TemporaryRedirect {
                url: public.url,
                status: TEMPORARY_REDIRECT_STATUS,
                cache_control: PRIVATE_NO_STORE.to_owned(),
            }),
        }
    }
}

fn validate_playback_url(url: &Url, allowed_origins: &BTreeSet<String>) -> Result<(), PortError> {
    if url.as_str().len() > MAX_URL_BYTES
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.port_or_known_default().is_none()
        || url.fragment().is_some()
        || !allowed_origins.contains(&url.origin().ascii_serialization())
    {
        return Err(contract_error(
            "presentation locator is unsafe or outside policy",
        ));
    }
    Ok(())
}

fn normalize_origin(value: &str) -> Result<String, ()> {
    let url = Url::parse(value).map_err(|_| ())?;
    let host_is_loopback = match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        _ => false,
    };
    if !matches!(url.scheme(), "http" | "https")
        || (url.scheme() == "http" && !host_is_loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.port_or_known_default().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(());
    }
    Ok(url.origin().ascii_serialization())
}

fn contract_error(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::ContractViolation)
        .with_safe_detail("presentation cannot be delivered safely")
        .with_private_diagnostic(private_diagnostic)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use chrono::{Duration, Utc};

    use crate::domain::{
        AvailabilityGeneration, CancellationToken, EffectSet, IdempotencySeed,
        PresentationGuarantees, PresentationLeaseMaterial, PresentationStableLifetime,
        RegistryGeneration, RequestVault,
    };

    use super::*;

    const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn context() -> RequestContext {
        RequestContext {
            correlation_token: "test-correlation".into(),
            idempotency_seed: IdempotencySeed::from_bytes([9; 32]),
            deadline: Utc::now() + Duration::seconds(30),
            cancellation: CancellationToken::default(),
            auth_scope_digest: DIGEST.into(),
            effect_grants: EffectSet::none(),
            registry_generation: RegistryGeneration::from_digest(DIGEST.into()),
            availability_generation: AvailabilityGeneration::initial(),
            vault: RequestVault::new(),
        }
    }

    fn renderer() -> SafeRenderer {
        SafeRenderer::new(BTreeSet::from(["https://playback.example".into()]))
            .expect("valid renderer")
    }

    fn presentation(
        context: &RequestContext,
        url: &str,
        headers: Vec<(String, String)>,
        expires_at: Option<chrono::DateTime<Utc>>,
    ) -> PresentationRef {
        let locator = context.vault.issue_presentation(PresentationLeaseMaterial {
            url: Url::parse(url).expect("test URL"),
            headers,
            expires_at,
        });
        PresentationRef::new(
            locator,
            "application/vnd.apple.mpegurl".into(),
            PresentationGuarantees {
                finite: true,
                random_access: true,
                reconnect: true,
                stable_lifetime: expires_at.map_or(
                    PresentationStableLifetime::Unbounded,
                    PresentationStableLifetime::Until,
                ),
            },
            expires_at,
        )
        .expect("valid presentation")
    }

    #[tokio::test]
    async fn renders_exact_metadata_and_temporary_redirect() {
        let context = context();
        let until = Utc::now() + Duration::hours(1);
        let presentation = presentation(
            &context,
            "https://playback.example/session/master.m3u8",
            Vec::new(),
            Some(until),
        );

        let metadata = renderer()
            .render(&presentation, DeliveryRequirements::MetadataJson, &context)
            .await
            .expect("metadata delivery");
        assert_eq!(
            metadata,
            Delivery::MetadataJson(PublicPresentation {
                url: "https://playback.example/session/master.m3u8".into(),
                media_type: "application/vnd.apple.mpegurl".into(),
                expires_at: Some(until),
                guarantees: presentation.guarantees.clone(),
            })
        );

        let redirect = renderer()
            .render(
                &presentation,
                DeliveryRequirements::TemporaryRedirect,
                &context,
            )
            .await
            .expect("redirect delivery");
        assert_eq!(
            redirect,
            Delivery::TemporaryRedirect {
                url: "https://playback.example/session/master.m3u8".into(),
                status: 307,
                cache_control: "no-store, private".into(),
            }
        );
    }

    #[tokio::test]
    async fn renders_only_proven_unbounded_expiry_as_null() {
        let context = context();
        let presentation = presentation(
            &context,
            "https://playback.example/session/direct.mp4",
            Vec::new(),
            None,
        );
        let Delivery::MetadataJson(metadata) = renderer()
            .render(&presentation, DeliveryRequirements::MetadataJson, &context)
            .await
            .expect("unbounded metadata")
        else {
            panic!("expected metadata delivery")
        };
        assert_eq!(metadata.expires_at, None);
        assert_eq!(
            metadata.guarantees.stable_lifetime,
            PresentationStableLifetime::Unbounded
        );
    }

    #[tokio::test]
    async fn rejects_headered_disallowed_expired_and_foreign_leases() {
        let request_context = context();
        let headered = presentation(
            &request_context,
            "https://playback.example/headered",
            vec![("authorization".into(), "sentinel".into())],
            None,
        );
        let error = renderer()
            .render(
                &headered,
                DeliveryRequirements::MetadataJson,
                &request_context,
            )
            .await
            .expect_err("headered presentation must fail");
        assert_eq!(error.kind(), PortErrorKind::ContractViolation);
        assert!(!format!("{error:?}").contains("sentinel"));

        let disallowed = presentation(
            &request_context,
            "https://other.example/session",
            Vec::new(),
            None,
        );
        assert_eq!(
            renderer()
                .render(
                    &disallowed,
                    DeliveryRequirements::MetadataJson,
                    &request_context,
                )
                .await
                .expect_err("disallowed origin must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );

        let expired_at = Utc::now() - Duration::seconds(1);
        let expired = presentation(
            &request_context,
            "https://playback.example/expired",
            Vec::new(),
            Some(expired_at),
        );
        assert_eq!(
            renderer()
                .render(
                    &expired,
                    DeliveryRequirements::MetadataJson,
                    &request_context,
                )
                .await
                .expect_err("expired presentation must fail")
                .kind(),
            PortErrorKind::Expired
        );

        let presentation = presentation(
            &request_context,
            "https://playback.example/foreign",
            Vec::new(),
            None,
        );
        let other_context = context();
        assert_eq!(
            renderer()
                .render(
                    &presentation,
                    DeliveryRequirements::MetadataJson,
                    &other_context,
                )
                .await
                .expect_err("foreign request vault must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );
    }

    #[tokio::test]
    async fn deadline_and_cancellation_are_checked_before_lease_projection() {
        let context = context();
        let presentation = presentation(
            &context,
            "https://playback.example/session",
            Vec::new(),
            None,
        );
        context.cancellation.cancel();
        assert_eq!(
            renderer()
                .render(
                    &presentation,
                    DeliveryRequirements::TemporaryRedirect,
                    &context,
                )
                .await
                .expect_err("cancelled request must fail")
                .kind(),
            PortErrorKind::DeadlineExceeded
        );
    }
}
