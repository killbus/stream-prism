use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use url::{Host, Url};

use crate::domain::{
    DurationState, EffectSet, MediaAsset, PresentationGuarantees, PresentationLeaseMaterial,
    PresentationRef, PresentationRequirements, PresentationStableLifetime, RequestContext,
    RequirementLevel, SourceStableLifetime, StreamKind, SupportState, MAX_URL_BYTES,
};
use crate::ports::{DirectLocatorMaterializer, PortError, PortErrorKind, Present};
use crate::registry::{
    DescriptorKey, PresentGuaranteeBasis, PresentInputContract, RegistrySnapshot,
    SealedPresentInvocation, SourceFactRequirements, SourceLifetimeRequirement,
};

pub const DIRECT_BUILTIN_ENTRYPOINT: &str = "presenter.direct.v1";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DirectPresenterConfigError {
    InvalidPlaybackOrigin,
    InvalidImplementationIdentity,
    InvocationGrantMismatch,
}

impl fmt::Display for DirectPresenterConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPlaybackOrigin => "invalid direct presenter playback origin",
            Self::InvalidImplementationIdentity => "invalid direct presenter identity",
            Self::InvocationGrantMismatch => "direct presenter invocation grant mismatch",
        })
    }
}

impl std::error::Error for DirectPresenterConfigError {}

#[derive(Clone)]
pub struct DirectPresenter {
    allowed_playback_origins: BTreeSet<String>,
    materializer: Arc<dyn DirectLocatorMaterializer>,
}

impl fmt::Debug for DirectPresenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectPresenter")
            .field(
                "allowed_playback_origin_count",
                &self.allowed_playback_origins.len(),
            )
            .field("materializer", &"<sealed>")
            .finish()
    }
}

#[derive(Clone)]
struct DirectPresenterConfig {
    allowed_playback_origins: BTreeSet<String>,
    implementation_id: String,
    implementation_revision: String,
    builtin_entrypoint: String,
}

impl fmt::Debug for DirectPresenterConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectPresenterConfig")
            .field(
                "allowed_playback_origin_count",
                &self.allowed_playback_origins.len(),
            )
            .field("implementation_id", &"<redacted>")
            .field("implementation_revision", &"<redacted>")
            .field("builtin_entrypoint", &"<redacted>")
            .finish()
    }
}

type ValidatedDirectSource = (
    Url,
    Option<chrono::DateTime<Utc>>,
    PresentationGuarantees,
    String,
);

impl DirectPresenter {
    pub(crate) fn validate_snapshot_compatibility(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: &BTreeSet<String>,
    ) -> Result<(), DirectPresenterConfigError> {
        Self::validated_config_from_snapshot(registry, descriptor, allowed_playback_origins.clone())
            .map(|_| ())
    }

    pub(crate) fn bind_from_snapshot(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: BTreeSet<String>,
        invocation: SealedPresentInvocation,
    ) -> Result<Self, DirectPresenterConfigError> {
        let config =
            Self::validated_config_from_snapshot(registry, descriptor, allowed_playback_origins)?;
        Self::bind(config, invocation)
    }

    fn validated_config_from_snapshot(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: BTreeSet<String>,
    ) -> Result<DirectPresenterConfig, DirectPresenterConfigError> {
        let mut config =
            Self::config_from_snapshot(registry, descriptor, allowed_playback_origins)?;
        config.allowed_playback_origins = Self::validate_config(&config)?;
        Ok(config)
    }

    fn config_from_snapshot(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: BTreeSet<String>,
    ) -> Result<DirectPresenterConfig, DirectPresenterConfigError> {
        let implementation = registry
            .descriptor(descriptor)
            .ok_or(DirectPresenterConfigError::InvalidImplementationIdentity)?;
        let crate::registry::ImplementationDescriptor::Present(present) = implementation else {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        };
        if present.common.key() != *descriptor
            || !present.common.required_effects.is_empty()
            || present.input_contract != Self::input_contract()
            || present.guarantee_basis != Self::guarantee_basis()
        {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        }
        let crate::registry::HostingBinding::Builtin { entrypoint } = &registry
            .binding(descriptor)
            .ok_or(DirectPresenterConfigError::InvalidImplementationIdentity)?
            .hosting
        else {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        };
        if entrypoint != DIRECT_BUILTIN_ENTRYPOINT {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        }
        let binding = registry
            .binding(descriptor)
            .ok_or(DirectPresenterConfigError::InvalidImplementationIdentity)?;
        if !binding.effect_grants.is_empty() {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        }
        Ok(DirectPresenterConfig {
            allowed_playback_origins,
            implementation_id: present.common.implementation_id.clone(),
            implementation_revision: present.common.revision.clone(),
            builtin_entrypoint: entrypoint.clone(),
        })
    }

    // Wired by the fixed pipeline in C5; C3 keeps concrete adapters disconnected.
    #[allow(dead_code)]
    fn bind(
        config: DirectPresenterConfig,
        invocation: SealedPresentInvocation,
    ) -> Result<Self, DirectPresenterConfigError> {
        let descriptor = DescriptorKey {
            implementation_id: config.implementation_id.clone(),
            revision: config.implementation_revision.clone(),
        };
        let materializer = invocation
            .bind_direct_locator_materializer(&descriptor, &config.builtin_entrypoint)
            .map_err(|_| DirectPresenterConfigError::InvocationGrantMismatch)?;
        Ok(Self {
            allowed_playback_origins: config.allowed_playback_origins,
            materializer: Arc::new(materializer),
        })
    }

    fn validate_config(
        config: &DirectPresenterConfig,
    ) -> Result<BTreeSet<String>, DirectPresenterConfigError> {
        crate::domain::validate_trusted_identifier(&config.implementation_id)
            .map_err(|_| DirectPresenterConfigError::InvalidImplementationIdentity)?;
        crate::domain::validate_revision(&config.implementation_revision)
            .map_err(|_| DirectPresenterConfigError::InvalidImplementationIdentity)?;
        if config.builtin_entrypoint.is_empty() || config.builtin_entrypoint.len() > 128 {
            return Err(DirectPresenterConfigError::InvalidImplementationIdentity);
        }
        let allowed_playback_origins = config
            .allowed_playback_origins
            .iter()
            .map(|origin| {
                normalize_origin(origin)
                    .map_err(|_| DirectPresenterConfigError::InvalidPlaybackOrigin)
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        if allowed_playback_origins.is_empty() {
            return Err(DirectPresenterConfigError::InvalidPlaybackOrigin);
        }
        Ok(allowed_playback_origins)
    }

    #[cfg(test)]
    fn with_materializer(
        config: DirectPresenterConfig,
        materializer: Arc<dyn DirectLocatorMaterializer>,
    ) -> Result<Self, DirectPresenterConfigError> {
        Ok(Self {
            allowed_playback_origins: Self::validate_config(&config)?,
            materializer,
        })
    }

    pub fn input_contract() -> PresentInputContract {
        PresentInputContract {
            minimum_representations: 1,
            maximum_representations: 1,
            aggregate_required_streams: BTreeSet::from([StreamKind::Audio, StreamKind::Video]),
            source_facts: SourceFactRequirements {
                finite: RequirementLevel::Any,
                random_access: RequirementLevel::Any,
                reconnect: RequirementLevel::Any,
                direct_delivery: RequirementLevel::Required,
                headerless: RequirementLevel::Required,
                stable_lifetime: SourceLifetimeRequirement::AtLeastSeconds(0),
            },
        }
    }

    pub fn guarantee_basis() -> PresentGuaranteeBasis {
        PresentGuaranteeBasis::PreserveSoleSource
    }

    fn validate_source(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<ValidatedDirectSource, PortError> {
        let now = Utc::now();
        if !context.has_time_remaining(now) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        if self.materializer.sealed_requirements() != requirements {
            return Err(PortError::new(PortErrorKind::EffectDenied)
                .with_safe_detail("presentation requirements are not sealed for this invocation"));
        }
        if asset.auth_scope_digest != context.auth_scope_digest {
            return Err(PortError::new(PortErrorKind::EffectDenied));
        }
        let [representation] = asset.representations.as_slice() else {
            return Err(unsatisfied(
                "direct presentation requires one representation",
            ));
        };
        if !representation
            .stream_kinds()
            .is_superset(&BTreeSet::from([StreamKind::Audio, StreamKind::Video]))
        {
            return Err(unsatisfied(
                "direct presentation requires audio and video streams",
            ));
        }
        if !representation.access.is_headerless()
            || representation.capabilities.direct_delivery != SupportState::Supported
            || matches!(
                representation.capabilities.stable_lifetime,
                SourceStableLifetime::Unknown
            )
        {
            return Err(unsatisfied(
                "source does not prove the direct presentation contract",
            ));
        }
        let Some(media_type) = representation.media_type.as_deref() else {
            return Err(unsatisfied("source media type is not proved"));
        };
        if matches!(
            representation.capabilities.stable_lifetime,
            SourceStableLifetime::Until(until) if until <= now
        ) {
            return Err(PortError::new(PortErrorKind::Expired));
        }
        if !representation
            .capabilities
            .requirement_failures(requirements, Some(media_type), now)
            .is_empty()
        {
            return Err(unsatisfied(
                "source evidence does not satisfy presentation requirements",
            ));
        }

        let material = self.materializer.materialize_direct_locator(
            asset,
            &representation.locator,
            requirements,
            context,
        )?;
        validate_playback_url(&material.url, &self.allowed_playback_origins)?;

        let (expires_at, stable_lifetime) = match representation.capabilities.stable_lifetime {
            SourceStableLifetime::Unknown => {
                return Err(unsatisfied("source lifetime is not proved"));
            }
            SourceStableLifetime::Until(until) => {
                if until <= now {
                    return Err(PortError::new(PortErrorKind::Expired));
                }
                if material.expires_at != Some(until) {
                    return Err(contract_error("source lease expiry is inconsistent"));
                }
                (Some(until), PresentationStableLifetime::Until(until))
            }
            SourceStableLifetime::Unbounded => {
                if material.expires_at.is_some() {
                    return Err(contract_error("unbounded source has a bounded lease"));
                }
                (None, PresentationStableLifetime::Unbounded)
            }
        };
        let guarantees = PresentationGuarantees {
            finite: representation.capabilities.duration == DurationState::Finite,
            random_access: representation.capabilities.random_access == SupportState::Supported,
            reconnect: representation.capabilities.reconnect == SupportState::Supported,
            stable_lifetime,
        };
        if !guarantees
            .requirement_failures(requirements, media_type, now)
            .is_empty()
        {
            return Err(unsatisfied(
                "preserved source guarantees do not satisfy requirements",
            ));
        }
        Ok((material.url, expires_at, guarantees, media_type.to_owned()))
    }
}

#[async_trait]
impl Present for DirectPresenter {
    fn required_effects(&self) -> EffectSet {
        EffectSet::none()
    }

    async fn present(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<PresentationRef, PortError> {
        let (url, expires_at, guarantees, media_type) =
            self.validate_source(asset, requirements, context)?;
        let locator = context.vault.issue_presentation(PresentationLeaseMaterial {
            url,
            headers: Vec::new(),
            expires_at,
        });
        PresentationRef::new(locator, media_type, guarantees, expires_at)
            .map_err(|_| contract_error("direct presentation violates the domain contract"))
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
            "playback locator is unsafe or outside policy",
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

fn unsatisfied(detail: &'static str) -> PortError {
    PortError::new(PortErrorKind::RequirementsUnsatisfied).with_safe_detail(detail)
}

fn contract_error(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::ContractViolation)
        .with_safe_detail("direct presentation contract was violated")
        .with_private_diagnostic(private_diagnostic)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use chrono::{Duration, Utc};

    use crate::domain::{
        AvailabilityGeneration, CancellationToken, CapabilityEvidence, DirectSourceMaterial,
        Effect, EvidenceMethod, IdempotencySeed, MediaStream, RegistryGeneration, RequestVault,
        SourceCapabilities, SourceLease, SourceLeaseMaterial, SourceRepresentation, StreamKind,
    };
    use crate::ports::{PortKind, Render};
    use crate::registry::{
        CapabilityDefinition, CapabilityKey, ConformanceRecord, DefinitionProvenance,
        DeploymentBinding, DescriptorCommon, EntailmentRule, HostingBinding, HostingKind,
        ImplementationDescriptor, PresentDescriptor, Preset, RecordTrustProof, RegistryBuildInput,
        RegistrySnapshot, TrustStore,
    };
    use crate::renderer::SafeRenderer;

    use super::*;

    const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    struct TestLeaseMaterializer {
        requirements: PresentationRequirements,
        material: DirectSourceMaterial,
        deny: bool,
    }

    impl DirectLocatorMaterializer for TestLeaseMaterializer {
        fn sealed_requirements(&self) -> &PresentationRequirements {
            &self.requirements
        }

        fn materialize_direct_locator(
            &self,
            _asset: &MediaAsset,
            _lease: &SourceLease,
            _requirements: &PresentationRequirements,
            _context: &RequestContext,
        ) -> Result<DirectSourceMaterial, PortError> {
            if self.deny {
                Err(PortError::new(PortErrorKind::EffectDenied))
            } else {
                Ok(self.material.clone())
            }
        }
    }

    fn context() -> RequestContext {
        RequestContext {
            correlation_token: "test-correlation".into(),
            idempotency_seed: IdempotencySeed::from_bytes([5; 32]),
            deadline: Utc::now() + Duration::seconds(30),
            cancellation: CancellationToken::default(),
            auth_scope_digest: DIGEST.into(),
            effect_grants: EffectSet::from_effects([Effect::Network]),
            registry_generation: RegistryGeneration::from_digest(DIGEST.into()),
            availability_generation: AvailabilityGeneration::initial(),
            vault: RequestVault::new(),
        }
    }

    fn requirements(minimum_lifetime_seconds: u64) -> PresentationRequirements {
        PresentationRequirements::new(
            vec!["video/mp4".into()],
            RequirementLevel::Required,
            RequirementLevel::Required,
            RequirementLevel::Required,
            minimum_lifetime_seconds,
        )
        .expect("valid requirements")
    }

    fn representation(
        context: &RequestContext,
        id: &str,
        url: &str,
        headers: Vec<(String, String)>,
        capabilities: SourceCapabilities,
    ) -> SourceRepresentation {
        let issued = context
            .vault
            .issue_source(source_material(url, headers, &capabilities));
        SourceRepresentation {
            id: id.into(),
            locator: issued.locator,
            access: issued.access,
            media_type: Some("video/mp4".into()),
            streams: vec![
                MediaStream {
                    kind: StreamKind::Video,
                    codec: Some("avc1".into()),
                },
                MediaStream {
                    kind: StreamKind::Audio,
                    codec: Some("mp4a".into()),
                },
            ],
            capabilities,
            evidence: CapabilityEvidence {
                issuer_implementation_id: "resolver.youtube".into(),
                issuer_revision: "1.0.0".into(),
                method: EvidenceMethod::WrapperContract,
                digest: DIGEST.into(),
            },
        }
    }

    fn proven_capabilities(lifetime: SourceStableLifetime) -> SourceCapabilities {
        SourceCapabilities {
            duration: DurationState::Finite,
            random_access: SupportState::Supported,
            reconnect: SupportState::Supported,
            direct_delivery: SupportState::Supported,
            stable_lifetime: lifetime,
        }
    }

    fn asset(representations: Vec<SourceRepresentation>) -> MediaAsset {
        MediaAsset::new("asset-1".into(), None, DIGEST.into(), representations)
            .expect("valid asset")
    }

    fn source_material(
        url: &str,
        headers: Vec<(String, String)>,
        capabilities: &SourceCapabilities,
    ) -> SourceLeaseMaterial {
        let url = Url::parse(url).expect("test URL");
        SourceLeaseMaterial {
            source_origin: url.origin().ascii_serialization(),
            url,
            headers,
            expires_at: match capabilities.stable_lifetime {
                SourceStableLifetime::Until(until) => Some(until),
                SourceStableLifetime::Unknown | SourceStableLifetime::Unbounded => None,
            },
            auth_scope_digest: DIGEST.into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        }
    }

    fn direct_material(
        url: &str,
        expires_at: Option<chrono::DateTime<Utc>>,
    ) -> DirectSourceMaterial {
        DirectSourceMaterial {
            url: Url::parse(url).expect("test URL"),
            expires_at,
        }
    }

    fn presenter(material: DirectSourceMaterial, minimum_lifetime_seconds: u64) -> DirectPresenter {
        let config = DirectPresenterConfig {
            allowed_playback_origins: BTreeSet::from(["https://cdn.example".into()]),
            implementation_id: "presenter.direct".into(),
            implementation_revision: "1.0.0".into(),
            builtin_entrypoint: "direct".into(),
        };
        DirectPresenter::with_materializer(
            config,
            Arc::new(TestLeaseMaterializer {
                requirements: requirements(minimum_lifetime_seconds),
                material,
                deny: false,
            }),
        )
        .expect("valid presenter")
    }

    fn dummy_material() -> DirectSourceMaterial {
        direct_material("https://cdn.example/media", None)
    }

    fn direct_registry() -> RegistrySnapshot {
        let mut definition = CapabilityDefinition {
            definition_digest: DIGEST.into(),
            provenance: DefinitionProvenance::CoreRelease,
            key: CapabilityKey {
                contract_id: "media.presentation.direct".into(),
                major: 1,
            },
            port: PortKind::Present,
            input_schema_fingerprint: DIGEST.into(),
            output_schema_fingerprint: DIGEST.into(),
            requirements_schema_fingerprint: DIGEST.into(),
            guarantees_schema_fingerprint: DIGEST.into(),
            entailment_rule: EntailmentRule::PositiveRequirementsV1,
            permitted_effects: EffectSet::none(),
            error_contract: BTreeSet::from([
                PortErrorKind::RequirementsUnsatisfied,
                PortErrorKind::Expired,
                PortErrorKind::ContractViolation,
            ]),
            conformance_suite_id: "direct.v1".into(),
            conformance_suite_digest: DIGEST.into(),
        };
        definition.seal_content_digest();

        let mut descriptor = ImplementationDescriptor::Present(PresentDescriptor {
            common: DescriptorCommon {
                implementation_id: "presenter.direct".into(),
                revision: "1.0.0".into(),
                artifact_digest: DIGEST.into(),
                capability: definition.key.clone(),
                definition_digest: definition.definition_digest.clone(),
                input_schema_fingerprint: DIGEST.into(),
                output_schema_fingerprint: DIGEST.into(),
                required_effects: EffectSet::none(),
                hosting: HostingKind::Builtin,
                conformance_record_digest: DIGEST.into(),
            },
            input_contract: DirectPresenter::input_contract(),
            guarantee_basis: DirectPresenter::guarantee_basis(),
        });
        let mut record = ConformanceRecord {
            record_digest: DIGEST.into(),
            descriptor_digest: descriptor.descriptor_digest(),
            implementation_id: "presenter.direct".into(),
            revision: "1.0.0".into(),
            artifact_digest: DIGEST.into(),
            capability: definition.key.clone(),
            definition_digest: definition.definition_digest.clone(),
            port: PortKind::Present,
            input_schema_fingerprint: DIGEST.into(),
            output_schema_fingerprint: DIGEST.into(),
            requirements_schema_fingerprint: DIGEST.into(),
            guarantees_schema_fingerprint: DIGEST.into(),
            entailment_rule: EntailmentRule::PositiveRequirementsV1,
            conformance_suite_id: "direct.v1".into(),
            conformance_suite_digest: DIGEST.into(),
            trust_proof: RecordTrustProof::Allowlisted,
        };
        record.seal_content_digest();
        let ImplementationDescriptor::Present(present_descriptor) = &mut descriptor else {
            unreachable!("test descriptor is Present")
        };
        present_descriptor.common.conformance_record_digest = record.record_digest.clone();
        let descriptor_key = present_descriptor.common.key();

        RegistrySnapshot::build(RegistryBuildInput {
            definitions: vec![definition.clone()],
            descriptors: vec![descriptor],
            conformance_records: vec![record.clone()],
            bindings: vec![DeploymentBinding {
                descriptor: descriptor_key,
                enabled: true,
                hosting: HostingBinding::Builtin {
                    entrypoint: "direct".into(),
                },
                effect_grants: EffectSet::none(),
                order: 0,
            }],
            presets: vec![Preset {
                name: "direct".into(),
                requirements: requirements(3_600),
                ordered_implementations: vec!["presenter.direct".into()],
            }],
            trust_store: TrustStore {
                trusted_definition_digests: BTreeSet::from([definition.definition_digest]),
                allowlisted_record_digests: BTreeSet::from([record.record_digest]),
                signed_record_attestations: BTreeSet::new(),
            },
        })
        .expect("valid Direct registry")
    }

    #[test]
    fn descriptor_contract_is_generic_preserve_sole_source() {
        let contract = DirectPresenter::input_contract();
        assert_eq!(contract.minimum_representations, 1);
        assert_eq!(contract.maximum_representations, 1);
        assert_eq!(
            contract.source_facts.direct_delivery,
            RequirementLevel::Required
        );
        assert_eq!(contract.source_facts.headerless, RequirementLevel::Required);
        assert_eq!(
            contract.source_facts.stable_lifetime,
            SourceLifetimeRequirement::AtLeastSeconds(0)
        );
        assert_eq!(
            DirectPresenter::guarantee_basis(),
            PresentGuaranteeBasis::PreserveSoleSource
        );
        assert_eq!(
            contract.aggregate_required_streams,
            BTreeSet::from([StreamKind::Audio, StreamKind::Video])
        );
        assert!(presenter(dummy_material(), 0).required_effects().is_empty());
    }

    #[tokio::test]
    async fn bounded_source_is_preserved_without_stronger_guarantees() {
        let context = context();
        let until = Utc::now() + Duration::hours(2);
        let asset = asset(vec![representation(
            &context,
            "av",
            "https://cdn.example/media",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Until(until)),
        )]);
        let presentation = presenter(
            direct_material("https://cdn.example/media", Some(until)),
            3_600,
        )
        .present(&asset, &requirements(3_600), &context)
        .await
        .expect("direct presentation");

        assert_eq!(presentation.expires_at, Some(until));
        assert_eq!(
            presentation.guarantees.stable_lifetime,
            PresentationStableLifetime::Until(until)
        );
        let material = context
            .vault
            .presentation(&presentation.locator)
            .expect("presentation lease");
        assert_eq!(material.url.as_str(), "https://cdn.example/media");
        assert!(material.headers.is_empty());
    }

    #[tokio::test]
    async fn proven_unbounded_source_remains_unbounded() {
        let context = context();
        let asset = asset(vec![representation(
            &context,
            "av",
            "https://cdn.example/media",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Unbounded),
        )]);
        let presentation = presenter(dummy_material(), 604_800)
            .present(&asset, &requirements(604_800), &context)
            .await
            .expect("unbounded direct presentation");

        assert_eq!(presentation.expires_at, None);
        assert_eq!(
            presentation.guarantees.stable_lifetime,
            PresentationStableLifetime::Unbounded
        );
    }

    #[tokio::test]
    async fn rejects_multiple_headered_unknown_and_disallowed_sources() {
        let cases = [
            (
                vec![
                    (
                        "one",
                        "https://cdn.example/one",
                        Vec::new(),
                        proven_capabilities(SourceStableLifetime::Unbounded),
                    ),
                    (
                        "two",
                        "https://cdn.example/two",
                        Vec::new(),
                        proven_capabilities(SourceStableLifetime::Unbounded),
                    ),
                ],
                PortErrorKind::RequirementsUnsatisfied,
            ),
            (
                vec![(
                    "headered",
                    "https://cdn.example/media",
                    vec![("user-agent".into(), "sentinel".into())],
                    proven_capabilities(SourceStableLifetime::Unbounded),
                )],
                PortErrorKind::RequirementsUnsatisfied,
            ),
            (
                vec![(
                    "unknown",
                    "https://cdn.example/media",
                    Vec::new(),
                    SourceCapabilities {
                        duration: DurationState::Unknown,
                        random_access: SupportState::Unknown,
                        reconnect: SupportState::Unknown,
                        direct_delivery: SupportState::Unknown,
                        stable_lifetime: SourceStableLifetime::Unknown,
                    },
                )],
                PortErrorKind::RequirementsUnsatisfied,
            ),
            (
                vec![(
                    "origin",
                    "https://other.example/media",
                    Vec::new(),
                    proven_capabilities(SourceStableLifetime::Unbounded),
                )],
                PortErrorKind::ContractViolation,
            ),
        ];

        for (sources, expected) in cases {
            let context = context();
            let material = sources
                .first()
                .map(|(_, url, _headers, capabilities)| {
                    let expires_at = match capabilities.stable_lifetime {
                        SourceStableLifetime::Until(until) => Some(until),
                        SourceStableLifetime::Unknown | SourceStableLifetime::Unbounded => None,
                    };
                    direct_material(url, expires_at)
                })
                .unwrap_or_else(dummy_material);
            let representations = sources
                .into_iter()
                .map(|(id, url, headers, capabilities)| {
                    representation(&context, id, url, headers, capabilities)
                })
                .collect();
            let error = presenter(material, 0)
                .present(&asset(representations), &requirements(0), &context)
                .await
                .expect_err("source must be rejected");
            assert_eq!(error.kind(), expected);
            assert!(!format!("{error:?}").contains("sentinel"));
        }
    }

    #[tokio::test]
    async fn rejects_expired_and_insufficient_lifetime() {
        let expired_context = context();
        let expired = Utc::now() - Duration::seconds(1);
        let expired_asset = asset(vec![representation(
            &expired_context,
            "expired",
            "https://cdn.example/expired",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Until(expired)),
        )]);
        assert_eq!(
            presenter(dummy_material(), 0)
                .present(&expired_asset, &requirements(0), &expired_context)
                .await
                .expect_err("expired source")
                .kind(),
            PortErrorKind::Expired
        );

        let brief_context = context();
        let brief = Utc::now() + Duration::seconds(30);
        let brief_asset = asset(vec![representation(
            &brief_context,
            "brief",
            "https://cdn.example/brief",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Until(brief)),
        )]);
        assert_eq!(
            presenter(dummy_material(), 60)
                .present(&brief_asset, &requirements(60), &brief_context)
                .await
                .expect_err("insufficient lifetime")
                .kind(),
            PortErrorKind::RequirementsUnsatisfied
        );
    }

    #[tokio::test]
    async fn grant_bound_materializer_denial_is_propagated() {
        let context = context();
        let presenter = DirectPresenter::with_materializer(
            DirectPresenterConfig {
                allowed_playback_origins: BTreeSet::from(["https://cdn.example".into()]),
                implementation_id: "presenter.direct".into(),
                implementation_revision: "1.0.0".into(),
                builtin_entrypoint: "direct".into(),
            },
            Arc::new(TestLeaseMaterializer {
                requirements: requirements(0),
                material: dummy_material(),
                deny: true,
            }),
        )
        .expect("valid presenter");
        let asset = asset(vec![representation(
            &context,
            "av",
            "https://cdn.example/media",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Unbounded),
        )]);
        assert_eq!(
            presenter
                .present(&asset, &requirements(0), &context)
                .await
                .expect_err("materializer denial must fail")
                .kind(),
            PortErrorKind::EffectDenied
        );
    }

    #[tokio::test]
    async fn selected_direct_invocation_renders_metadata_and_safe_redirect() {
        let registry = direct_registry();
        let availability = registry.availability_state().snapshot();
        let mut context = context();
        context.registry_generation = registry.generation().clone();
        context.availability_generation = availability.generation();
        let until = Utc::now() + Duration::hours(2);
        let selected_asset = asset(vec![representation(
            &context,
            "av",
            "https://cdn.example/media",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Until(until)),
        )]);
        let selection = registry
            .select_present("direct", &selected_asset, &availability, Utc::now())
            .expect("selection report")
            .selected
            .expect("Direct selected");
        let invocation = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("selection sealed");
        let presenter = DirectPresenter::bind(
            DirectPresenterConfig {
                allowed_playback_origins: BTreeSet::from(["https://cdn.example".into()]),
                implementation_id: "presenter.direct".into(),
                implementation_revision: "1.0.0".into(),
                builtin_entrypoint: "direct".into(),
            },
            invocation,
        )
        .expect("Direct invocation bound");
        let unselected_asset = asset(vec![representation(
            &context,
            "other-av",
            "https://cdn.example/other",
            Vec::new(),
            proven_capabilities(SourceStableLifetime::Until(until)),
        )]);
        assert_eq!(
            presenter
                .present(&unselected_asset, selection.requirements(), &context)
                .await
                .expect_err("sealed Direct invocation must reject another asset in the same vault")
                .kind(),
            PortErrorKind::EffectDenied
        );
        let presentation = presenter
            .present(&selected_asset, selection.requirements(), &context)
            .await
            .expect("Direct presentation");
        let renderer = SafeRenderer::for_test(BTreeSet::from(["https://cdn.example".into()]))
            .expect("safe renderer");

        let metadata = renderer
            .render(
                &presentation,
                crate::domain::DeliveryRequirements::MetadataJson,
                &context,
            )
            .await
            .expect("metadata delivery");
        assert!(matches!(
            metadata,
            crate::domain::Delivery::MetadataJson(ref public)
                if public.url == "https://cdn.example/media"
                    && public.media_type == "video/mp4"
                    && public.expires_at == Some(until)
        ));

        let redirect = renderer
            .render(
                &presentation,
                crate::domain::DeliveryRequirements::TemporaryRedirect,
                &context,
            )
            .await
            .expect("redirect delivery");
        assert_eq!(
            redirect,
            crate::domain::Delivery::TemporaryRedirect {
                url: "https://cdn.example/media".into(),
                status: 307,
                cache_control: "no-store, private".into(),
            }
        );
    }
}
