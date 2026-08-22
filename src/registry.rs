use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::domain::{
    normalize_media_type, validate_revision, validate_sha256_digest, validate_trusted_identifier,
    AvailabilityGeneration, DeliveryRequirements, DirectSourceMaterial, DurationState, Effect,
    EffectSet, EvidenceMethod, MediaAsset, PresentationRequirements, RegistryGeneration,
    RequestContext, RequestVaultScope, RequirementLevel, SourceLease, SourceLeaseMaterial,
    SourceStableLifetime, StreamKind, SupportState, MAX_MINIMUM_LIFETIME_SECONDS,
    MAX_REPRESENTATIONS,
};
use crate::ports::{
    DirectLocatorMaterializer, LeaseMaterializer, PortError, PortErrorKind, PortKind,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityKey {
    pub contract_id: String,
    pub major: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DefinitionProvenance {
    CoreRelease,
    OperatorTrustStore,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntailmentRule {
    PositiveRequirementsV1,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityDefinition {
    pub definition_digest: String,
    pub provenance: DefinitionProvenance,
    pub key: CapabilityKey,
    pub port: PortKind,
    pub input_schema_fingerprint: String,
    pub output_schema_fingerprint: String,
    pub requirements_schema_fingerprint: String,
    pub guarantees_schema_fingerprint: String,
    pub entailment_rule: EntailmentRule,
    pub permitted_effects: EffectSet,
    pub error_contract: BTreeSet<PortErrorKind>,
    pub conformance_suite_id: String,
    pub conformance_suite_digest: String,
}

impl CapabilityDefinition {
    pub fn content_digest(&self) -> String {
        let mut canonical = CanonicalDigest::new("capability-definition/1");
        encode_definition_content(&mut canonical, self);
        canonical.finish()
    }

    pub fn seal_content_digest(&mut self) {
        self.definition_digest = self.content_digest();
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostingKind {
    Builtin,
    Rpc,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DescriptorCommon {
    pub implementation_id: String,
    pub revision: String,
    pub artifact_digest: String,
    pub capability: CapabilityKey,
    pub definition_digest: String,
    pub input_schema_fingerprint: String,
    pub output_schema_fingerprint: String,
    pub required_effects: EffectSet,
    pub hosting: HostingKind,
    pub conformance_record_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DescriptorKey {
    pub implementation_id: String,
    pub revision: String,
}

impl DescriptorCommon {
    pub fn key(&self) -> DescriptorKey {
        DescriptorKey {
            implementation_id: self.implementation_id.clone(),
            revision: self.revision.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveDescriptor {
    pub common: DescriptorCommon,
    pub accepted_resource_schemes: BTreeSet<String>,
    pub produced_evidence_methods: BTreeSet<EvidenceMethod>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(tag = "kind", content = "seconds", rename_all = "snake_case")]
pub enum SourceLifetimeRequirement {
    Any,
    AtLeastSeconds(u64),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFactRequirements {
    pub finite: RequirementLevel,
    pub random_access: RequirementLevel,
    pub reconnect: RequirementLevel,
    pub direct_delivery: RequirementLevel,
    pub headerless: RequirementLevel,
    pub stable_lifetime: SourceLifetimeRequirement,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentInputContract {
    pub minimum_representations: usize,
    pub maximum_representations: usize,
    pub aggregate_required_streams: BTreeSet<StreamKind>,
    pub source_facts: SourceFactRequirements,
}

impl PresentInputContract {
    fn rejection_reasons(
        &self,
        asset: &MediaAsset,
        now: DateTime<Utc>,
    ) -> BTreeSet<RejectionReason> {
        let mut reasons = BTreeSet::new();
        if !(self.minimum_representations..=self.maximum_representations)
            .contains(&asset.representations.len())
            || !asset
                .stream_kinds()
                .is_superset(&self.aggregate_required_streams)
        {
            reasons.insert(RejectionReason::InputCapsUnsupported);
        }
        for representation in &asset.representations {
            if matches!(
                representation.capabilities.stable_lifetime,
                SourceStableLifetime::Until(until) if until <= now
            ) {
                reasons.insert(RejectionReason::Expired);
            }
            if !self.source_facts.entails(representation, now) {
                reasons.insert(RejectionReason::InputCapsUnsupported);
            }
        }
        reasons
    }
}

impl SourceFactRequirements {
    fn entails(
        &self,
        representation: &crate::domain::SourceRepresentation,
        now: DateTime<Utc>,
    ) -> bool {
        let capabilities = &representation.capabilities;
        (self.finite == RequirementLevel::Any || capabilities.duration == DurationState::Finite)
            && (self.random_access == RequirementLevel::Any
                || capabilities.random_access == SupportState::Supported)
            && (self.reconnect == RequirementLevel::Any
                || capabilities.reconnect == SupportState::Supported)
            && (self.direct_delivery == RequirementLevel::Any
                || capabilities.direct_delivery == SupportState::Supported)
            && (self.headerless == RequirementLevel::Any || representation.access.is_headerless())
            && match self.stable_lifetime {
                SourceLifetimeRequirement::Any => true,
                SourceLifetimeRequirement::AtLeastSeconds(minimum) => {
                    match capabilities.stable_lifetime {
                        SourceStableLifetime::Unknown => false,
                        SourceStableLifetime::Unbounded => true,
                        SourceStableLifetime::Until(until) => {
                            (until - now).num_seconds().max(0) as u64 >= minimum
                        }
                    }
                }
            }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "seconds", rename_all = "snake_case")]
pub enum StableLifetimeClaim {
    AtLeastSeconds(u64),
    Unbounded,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProducedGuarantees {
    pub media_types: BTreeSet<String>,
    pub finite: bool,
    pub random_access: bool,
    pub reconnect: bool,
    pub stable_lifetime: StableLifetimeClaim,
}

impl ProducedGuarantees {
    fn facts(&self) -> GuaranteeFacts {
        GuaranteeFacts {
            media_types: self.media_types.clone(),
            finite: self.finite,
            random_access: self.random_access,
            reconnect: self.reconnect,
            stable_lifetime: match self.stable_lifetime {
                StableLifetimeClaim::AtLeastSeconds(seconds) => {
                    GuaranteeLifetimeFact::AtLeastSeconds(seconds)
                }
                StableLifetimeClaim::Unbounded => GuaranteeLifetimeFact::Unbounded,
            },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum GuaranteeLifetimeFact {
    Unknown,
    AtLeastSeconds(u64),
    Unbounded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct GuaranteeFacts {
    media_types: BTreeSet<String>,
    finite: bool,
    random_access: bool,
    reconnect: bool,
    stable_lifetime: GuaranteeLifetimeFact,
}

impl GuaranteeFacts {
    fn selected_media_type(&self, requirements: &PresentationRequirements) -> Option<String> {
        requirements
            .accepted_media_types
            .iter()
            .find(|media_type| self.media_types.contains(*media_type))
            .cloned()
    }

    fn requirement_failures(
        &self,
        requirements: &PresentationRequirements,
    ) -> Vec<RejectionReason> {
        let mut failures = Vec::new();
        if self.selected_media_type(requirements).is_none() {
            failures.push(RejectionReason::MediaTypeUnsatisfied);
        }
        if requirements.finite == RequirementLevel::Required && !self.finite {
            failures.push(RejectionReason::FiniteUnsatisfied);
        }
        if requirements.random_access == RequirementLevel::Required && !self.random_access {
            failures.push(RejectionReason::RandomAccessUnsatisfied);
        }
        if requirements.reconnect == RequirementLevel::Required && !self.reconnect {
            failures.push(RejectionReason::ReconnectUnsatisfied);
        }
        let lifetime_satisfies = match self.stable_lifetime {
            GuaranteeLifetimeFact::Unknown => false,
            GuaranteeLifetimeFact::Unbounded => true,
            GuaranteeLifetimeFact::AtLeastSeconds(seconds) => {
                seconds >= requirements.minimum_lifetime_seconds
            }
        };
        if !lifetime_satisfies {
            failures.push(RejectionReason::LifetimeUnsatisfied);
        }
        failures
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "guarantees", rename_all = "snake_case")]
pub enum PresentGuaranteeBasis {
    Conformance(ProducedGuarantees),
    PreserveSoleSource,
}

impl PresentGuaranteeBasis {
    fn facts(&self, asset: &MediaAsset, now: DateTime<Utc>) -> Option<GuaranteeFacts> {
        match self {
            Self::Conformance(guarantees) => Some(guarantees.facts()),
            Self::PreserveSoleSource => {
                let [representation] = asset.representations.as_slice() else {
                    return None;
                };
                let media_types = representation.media_type.iter().cloned().collect();
                let stable_lifetime = match representation.capabilities.stable_lifetime {
                    SourceStableLifetime::Unknown => GuaranteeLifetimeFact::Unknown,
                    SourceStableLifetime::Unbounded => GuaranteeLifetimeFact::Unbounded,
                    SourceStableLifetime::Until(until) => GuaranteeLifetimeFact::AtLeastSeconds(
                        (until - now).num_seconds().max(0) as u64,
                    ),
                };
                Some(GuaranteeFacts {
                    media_types,
                    finite: representation.capabilities.duration == DurationState::Finite,
                    random_access: representation.capabilities.random_access
                        == SupportState::Supported,
                    reconnect: representation.capabilities.reconnect == SupportState::Supported,
                    stable_lifetime,
                })
            }
        }
    }

    fn can_potentially_satisfy(&self, requirements: &PresentationRequirements) -> bool {
        match self {
            Self::Conformance(guarantees) => guarantees
                .facts()
                .requirement_failures(requirements)
                .is_empty(),
            Self::PreserveSoleSource => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentDescriptor {
    pub common: DescriptorCommon,
    pub input_contract: PresentInputContract,
    pub guarantee_basis: PresentGuaranteeBasis,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RenderDescriptor {
    pub common: DescriptorCommon,
    pub accepted_media_types: BTreeSet<String>,
    pub delivery_kinds: BTreeSet<DeliveryRequirements>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "port", rename_all = "snake_case")]
pub enum ImplementationDescriptor {
    Resolve(ResolveDescriptor),
    Present(PresentDescriptor),
    Render(RenderDescriptor),
}

impl ImplementationDescriptor {
    pub fn common(&self) -> &DescriptorCommon {
        match self {
            Self::Resolve(descriptor) => &descriptor.common,
            Self::Present(descriptor) => &descriptor.common,
            Self::Render(descriptor) => &descriptor.common,
        }
    }

    #[cfg(test)]
    fn common_mut(&mut self) -> &mut DescriptorCommon {
        match self {
            Self::Resolve(descriptor) => &mut descriptor.common,
            Self::Present(descriptor) => &mut descriptor.common,
            Self::Render(descriptor) => &mut descriptor.common,
        }
    }

    pub fn port(&self) -> PortKind {
        match self {
            Self::Resolve(_) => PortKind::Resolve,
            Self::Present(_) => PortKind::Present,
            Self::Render(_) => PortKind::Render,
        }
    }

    pub fn descriptor_digest(&self) -> String {
        let mut canonical = CanonicalDigest::new("implementation-descriptor/1");
        // The record digest is deliberately excluded: the descriptor pins the
        // record, while the record binds every semantic descriptor claim.
        // Including both digests in each other would create a circular hash.
        encode_descriptor(&mut canonical, self, false);
        canonical.finish()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRecordAttestation {
    pub record_digest: String,
    pub signer_id: String,
    pub signature_digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordTrustProof {
    Allowlisted,
    Signed {
        signer_id: String,
        signature_digest: String,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TrustStore {
    /// Loaded from the Core release trust roots or a separate operator trust
    /// store, never from deployment bindings or presets.
    pub trusted_definition_digests: BTreeSet<String>,
    pub allowlisted_record_digests: BTreeSet<String>,
    /// Signature checks are performed outside the registry loader. Each entry
    /// is the operator-trusted verification result for one exact record/signature.
    pub signed_record_attestations: BTreeSet<SignedRecordAttestation>,
}

impl TrustStore {
    fn trusts(&self, record: &ConformanceRecord) -> bool {
        match &record.trust_proof {
            RecordTrustProof::Allowlisted => self
                .allowlisted_record_digests
                .contains(&record.record_digest),
            RecordTrustProof::Signed {
                signer_id,
                signature_digest,
            } => self
                .signed_record_attestations
                .contains(&SignedRecordAttestation {
                    record_digest: record.record_digest.clone(),
                    signer_id: signer_id.clone(),
                    signature_digest: signature_digest.clone(),
                }),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConformanceRecord {
    pub record_digest: String,
    pub descriptor_digest: String,
    pub implementation_id: String,
    pub revision: String,
    pub artifact_digest: String,
    pub capability: CapabilityKey,
    pub definition_digest: String,
    pub port: PortKind,
    pub input_schema_fingerprint: String,
    pub output_schema_fingerprint: String,
    pub requirements_schema_fingerprint: String,
    pub guarantees_schema_fingerprint: String,
    pub entailment_rule: EntailmentRule,
    pub conformance_suite_id: String,
    pub conformance_suite_digest: String,
    pub trust_proof: RecordTrustProof,
}

impl ConformanceRecord {
    pub fn content_digest(&self) -> String {
        let mut canonical = CanonicalDigest::new("conformance-record/1");
        canonical.field("descriptor_digest", &self.descriptor_digest);
        canonical.field("implementation_id", &self.implementation_id);
        canonical.field("revision", &self.revision);
        canonical.field("artifact_digest", &self.artifact_digest);
        encode_capability_key(&mut canonical, &self.capability);
        canonical.field("definition_digest", &self.definition_digest);
        canonical.field("port", port_name(self.port));
        canonical.field("input_schema", &self.input_schema_fingerprint);
        canonical.field("output_schema", &self.output_schema_fingerprint);
        canonical.field("requirements_schema", &self.requirements_schema_fingerprint);
        canonical.field("guarantees_schema", &self.guarantees_schema_fingerprint);
        canonical.field(
            "entailment_rule",
            entailment_rule_name(self.entailment_rule),
        );
        canonical.field("suite_id", &self.conformance_suite_id);
        canonical.field("suite_digest", &self.conformance_suite_digest);
        canonical.finish()
    }

    pub fn seal_content_digest(&mut self) {
        self.record_digest = self.content_digest();
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostingBinding {
    Builtin {
        entrypoint: String,
    },
    Rpc {
        endpoint_origin: String,
        secret_ref: Option<String>,
    },
}

impl HostingBinding {
    pub fn kind(&self) -> HostingKind {
        match self {
            Self::Builtin { .. } => HostingKind::Builtin,
            Self::Rpc { .. } => HostingKind::Rpc,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeploymentBinding {
    pub descriptor: DescriptorKey,
    pub enabled: bool,
    pub hosting: HostingBinding,
    pub effect_grants: EffectSet,
    pub order: u32,
}

// The invocation adapter is added in C3/C4; C2 alone owns and seals this grant.
#[derive(Clone, Eq, PartialEq)]
pub(crate) enum SealedInvocationTarget {
    Builtin { entrypoint: String },
    Rpc { endpoint_origin: String },
}

impl fmt::Debug for SealedInvocationTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Builtin { .. } => f.write_str("Builtin(<redacted>)"),
            Self::Rpc { .. } => f.write_str("Rpc(<redacted>)"),
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct SealedInvocationGrant {
    descriptor: DescriptorKey,
    target: SealedInvocationTarget,
    registry_generation: RegistryGeneration,
    availability_generation: AvailabilityGeneration,
    request_scope: RequestVaultScope,
    requirements_digest: String,
    required_effects: EffectSet,
    effect_grants: EffectSet,
    selected_asset: MediaAsset,
}

impl fmt::Debug for SealedInvocationGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedInvocationGrant")
            .field("descriptor", &self.descriptor)
            .field("target", &self.target)
            .field("registry_generation", &self.registry_generation)
            .field("availability_generation", &self.availability_generation)
            .field("request_scope", &self.request_scope)
            .field("requirements_digest", &self.requirements_digest)
            .field("required_effects", &self.required_effects)
            .field("effect_grants", &self.effect_grants)
            .field("selected_asset", &"<sealed>")
            .finish()
    }
}

#[derive(Debug)]
pub(crate) struct SealedPresentInvocation {
    selection: SealedSelection,
    grant: SealedInvocationGrant,
}

impl SealedPresentInvocation {
    #[cfg(test)]
    pub(crate) fn selection(&self) -> &SealedSelection {
        &self.selection
    }

    #[cfg(test)]
    pub(crate) fn requirements_digest(&self) -> &str {
        &self.grant.requirements_digest
    }

    // Reserved for C4 RPC and builtin-HLS adapters. Direct uses only the
    // credential-free bind_direct_locator_materializer projection below.
    #[allow(dead_code)]
    pub(crate) fn bind_materializer(
        self,
        expected_descriptor: &DescriptorKey,
        expected_target: &SealedInvocationTarget,
        expected_required_effects: &EffectSet,
    ) -> Result<GrantBoundLeaseMaterializer, InvocationBindingError> {
        if self.selection.descriptor != self.grant.descriptor
            || &self.grant.descriptor != expected_descriptor
        {
            return Err(InvocationBindingError::Descriptor);
        }
        if &self.grant.target != expected_target {
            return Err(InvocationBindingError::Target);
        }
        if expected_required_effects.is_empty()
            || &self.grant.required_effects != expected_required_effects
            || !self
                .grant
                .effect_grants
                .is_superset(expected_required_effects)
        {
            return Err(InvocationBindingError::Effects);
        }
        if requirements_digest(&self.selection.requirements) != self.grant.requirements_digest {
            return Err(InvocationBindingError::Requirements);
        }
        Ok(GrantBoundLeaseMaterializer {
            requirements: self.selection.requirements,
            grant: self.grant,
        })
    }

    pub(crate) fn bind_direct_locator_materializer(
        self,
        expected_descriptor: &DescriptorKey,
        expected_entrypoint: &str,
    ) -> Result<GrantBoundDirectLocatorMaterializer, InvocationBindingError> {
        if self.selection.descriptor != self.grant.descriptor
            || &self.grant.descriptor != expected_descriptor
        {
            return Err(InvocationBindingError::Descriptor);
        }
        if self.grant.target
            != (SealedInvocationTarget::Builtin {
                entrypoint: expected_entrypoint.to_owned(),
            })
        {
            return Err(InvocationBindingError::Target);
        }
        if !self.grant.required_effects.is_empty() {
            return Err(InvocationBindingError::Effects);
        }
        if requirements_digest(&self.selection.requirements) != self.grant.requirements_digest {
            return Err(InvocationBindingError::Requirements);
        }
        Ok(GrantBoundDirectLocatorMaterializer {
            inner: GrantBoundLeaseMaterializer {
                requirements: self.selection.requirements,
                grant: self.grant,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InvocationBindingError {
    Descriptor,
    Target,
    Effects,
    Requirements,
}

#[derive(Debug)]
pub(crate) struct GrantBoundLeaseMaterializer {
    requirements: PresentationRequirements,
    grant: SealedInvocationGrant,
}

impl GrantBoundLeaseMaterializer {
    fn authorize_source(
        &self,
        asset: &MediaAsset,
        lease: &SourceLease,
        requirements: &PresentationRequirements,
        requested_effects: &EffectSet,
        context: &RequestContext,
    ) -> Result<SourceLeaseMaterial, PortError> {
        let now = Utc::now();
        if !context.has_time_remaining(now) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        if requirements != &self.requirements
            || requirements_digest(requirements) != self.grant.requirements_digest
        {
            return Err(materialization_denied(
                "presentation requirements do not match the sealed selection",
            ));
        }
        if asset != &self.grant.selected_asset {
            return Err(materialization_denied(
                "media asset does not match the sealed selection",
            ));
        }
        if !self
            .grant
            .selected_asset
            .representations
            .iter()
            .any(|representation| &representation.locator == lease)
        {
            return Err(materialization_denied(
                "source lease is not part of the sealed selection",
            ));
        }
        if self.grant.registry_generation != context.registry_generation
            || self.grant.availability_generation != context.availability_generation
            || self.grant.request_scope != context.vault.scope()
        {
            return Err(materialization_denied(
                "invocation grant is not valid for this request",
            ));
        }
        if !context
            .effect_grants
            .is_superset(&self.grant.required_effects)
            || !self.grant.effect_grants.is_superset(requested_effects)
            || !context.effect_grants.is_superset(requested_effects)
        {
            return Err(materialization_denied(
                "invocation effects do not authorize source materialization",
            ));
        }
        let material = context
            .vault
            .materialize_source(self.grant.request_scope, lease)
            .ok_or_else(|| {
                materialization_denied("source lease is outside the sealed request scope")
            })?;
        if material.auth_scope_digest != context.auth_scope_digest
            || !material.allowed_effects.is_superset(requested_effects)
        {
            return Err(materialization_denied(
                "source lease does not authorize the requested scope or effects",
            ));
        }
        if material
            .expires_at
            .is_some_and(|expires_at| expires_at <= now)
        {
            return Err(PortError::new(PortErrorKind::Expired));
        }
        let loopback = match material.url.host() {
            Some(Host::Domain("localhost")) => true,
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            _ => false,
        };
        if !matches!(material.url.scheme(), "http" | "https")
            || (material.url.scheme() == "http" && !loopback)
            || !material.url.username().is_empty()
            || material.url.password().is_some()
            || material.url.host().is_none()
            || material.url.port_or_known_default().is_none()
            || material.url.fragment().is_some()
            || material.url.origin().ascii_serialization() != material.source_origin
        {
            return Err(materialization_contract_violation(
                "source lease transport or origin is inconsistent",
            ));
        }
        Ok(material)
    }
}

impl LeaseMaterializer for GrantBoundLeaseMaterializer {
    fn materialize_source(
        &self,
        asset: &MediaAsset,
        lease: &SourceLease,
        requirements: &PresentationRequirements,
        requested_effects: &EffectSet,
        context: &RequestContext,
    ) -> Result<SourceLeaseMaterial, PortError> {
        self.authorize_source(asset, lease, requirements, requested_effects, context)
    }
}

#[derive(Debug)]
pub(crate) struct GrantBoundDirectLocatorMaterializer {
    inner: GrantBoundLeaseMaterializer,
}

impl DirectLocatorMaterializer for GrantBoundDirectLocatorMaterializer {
    fn sealed_requirements(&self) -> &PresentationRequirements {
        &self.inner.requirements
    }

    fn materialize_direct_locator(
        &self,
        asset: &MediaAsset,
        lease: &SourceLease,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<DirectSourceMaterial, PortError> {
        let material =
            self.inner
                .authorize_source(asset, lease, requirements, &EffectSet::none(), context)?;
        if !material.headers.is_empty() {
            return Err(PortError::new(PortErrorKind::RequirementsUnsatisfied)
                .with_safe_detail("direct presentation requires a headerless source"));
        }
        Ok(DirectSourceMaterial {
            url: material.url,
            expires_at: material.expires_at,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InvocationGrantError {
    GenerationMismatch,
    SelectionBindingMismatch,
    SelectionAssetMismatch,
    Unavailable,
    EffectDenied,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preset {
    pub name: String,
    pub requirements: PresentationRequirements,
    pub ordered_implementations: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegistryBuildInput {
    pub definitions: Vec<CapabilityDefinition>,
    pub descriptors: Vec<ImplementationDescriptor>,
    pub conformance_records: Vec<ConformanceRecord>,
    pub bindings: Vec<DeploymentBinding>,
    pub presets: Vec<Preset>,
    pub trust_store: TrustStore,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegistryBuildError {
    InvalidTrustedValue { field: &'static str },
    DefinitionDigestMismatch(CapabilityKey),
    DefinitionTrustMismatch(CapabilityKey),
    DuplicateDefinition(CapabilityKey),
    DuplicateDescriptor(DescriptorKey),
    DuplicateConformanceRecord(String),
    UnreferencedDefinition(CapabilityKey),
    UnreferencedDescriptor(DescriptorKey),
    UnreferencedConformanceRecord(String),
    UntrustedConformanceRecord(String),
    DuplicateBinding(DescriptorKey),
    DuplicatePreset(String),
    MissingDefinition(DescriptorKey),
    ContractMismatch(DescriptorKey),
    MissingConformanceRecord(DescriptorKey),
    ConformanceRecordMismatch(DescriptorKey),
    TrustMismatch(DescriptorKey),
    MissingDescriptor(DescriptorKey),
    HostingUnsupported(DescriptorKey),
    EffectDenied(DescriptorKey),
    DuplicateBoundImplementation(String),
    InvalidPreset(String),
    PresetHasNoCandidate(String),
}

impl fmt::Display for RegistryBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "registry validation failed: {self:?}")
    }
}

impl std::error::Error for RegistryBuildError {}

#[derive(Clone)]
pub struct RegistrySnapshot {
    generation: RegistryGeneration,
    definitions: Arc<BTreeMap<CapabilityKey, CapabilityDefinition>>,
    descriptors: Arc<BTreeMap<DescriptorKey, ImplementationDescriptor>>,
    records: Arc<BTreeMap<String, ConformanceRecord>>,
    bindings: Arc<BTreeMap<DescriptorKey, DeploymentBinding>>,
    bindings_by_implementation: Arc<BTreeMap<String, DescriptorKey>>,
    presets: Arc<BTreeMap<String, Preset>>,
}

impl fmt::Debug for RegistrySnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegistrySnapshot")
            .field("generation", &self.generation)
            .field("definition_count", &self.definitions.len())
            .field("descriptor_count", &self.descriptors.len())
            .field("record_count", &self.records.len())
            .field("binding_count", &self.bindings.len())
            .field("preset_count", &self.presets.len())
            .finish()
    }
}

impl RegistrySnapshot {
    pub fn build(input: RegistryBuildInput) -> Result<Self, RegistryBuildError> {
        let definitions = normalize_definitions(input.definitions, &input.trust_store)?;
        let descriptors = normalize_descriptors(input.descriptors)?;
        let records = normalize_records(input.conformance_records)?;

        for (key, descriptor) in &descriptors {
            validate_descriptor(key, descriptor, &definitions, &records, &input.trust_store)?;
        }

        validate_trusted_artifact_closure(
            &definitions,
            &descriptors,
            &records,
            &input.trust_store,
        )?;

        let (bindings, bindings_by_implementation) =
            normalize_bindings(input.bindings, &descriptors, &definitions)?;
        for key in descriptors.keys() {
            if !bindings.contains_key(key) {
                return Err(RegistryBuildError::UnreferencedDescriptor(key.clone()));
            }
        }
        let presets = normalize_presets(
            input.presets,
            &descriptors,
            &bindings,
            &bindings_by_implementation,
        )?;

        let generation = calculate_registry_generation(
            &definitions,
            &descriptors,
            &records,
            &bindings,
            &presets,
        );
        Ok(Self {
            generation,
            definitions: Arc::new(definitions),
            descriptors: Arc::new(descriptors),
            records: Arc::new(records),
            bindings: Arc::new(bindings),
            bindings_by_implementation: Arc::new(bindings_by_implementation),
            presets: Arc::new(presets),
        })
    }

    pub fn generation(&self) -> &RegistryGeneration {
        &self.generation
    }

    pub(crate) fn bind_effective_deployment(&mut self, deployment_fingerprint: &str) {
        let mut canonical = CanonicalDigest::new("effective-deployment/1");
        canonical.field("registry_generation", self.generation.as_str());
        canonical.field("deployment_fingerprint", deployment_fingerprint);
        self.generation = RegistryGeneration::from_digest(canonical.finish());
    }

    pub fn definition(&self, key: &CapabilityKey) -> Option<&CapabilityDefinition> {
        self.definitions.get(key)
    }

    pub fn descriptor(&self, key: &DescriptorKey) -> Option<&ImplementationDescriptor> {
        self.descriptors.get(key)
    }

    pub fn conformance_record(&self, digest: &str) -> Option<&ConformanceRecord> {
        self.records.get(digest)
    }

    pub fn binding(&self, key: &DescriptorKey) -> Option<&DeploymentBinding> {
        self.bindings.get(key)
    }

    pub fn preset(&self, name: &str) -> Option<&Preset> {
        self.presets.get(name)
    }

    pub fn availability_state(&self) -> AvailabilityState {
        let statuses = self
            .bindings
            .iter()
            .filter(|(_, binding)| binding.enabled)
            .map(|(key, _)| (key.clone(), AvailabilityStatus::Available))
            .collect();
        AvailabilityState {
            registry_generation: self.generation.clone(),
            inner: Mutex::new(AvailabilityInner {
                generation: AvailabilityGeneration::initial(),
                statuses,
            }),
        }
    }

    pub fn select_present(
        &self,
        preset_name: &str,
        asset: &MediaAsset,
        availability: &AvailabilitySnapshot,
        now: DateTime<Utc>,
    ) -> Result<SelectionReport, SelectionError> {
        if availability.registry_generation != self.generation {
            return Err(SelectionError::GenerationMismatch);
        }
        let requirements = self
            .presets
            .get(preset_name)
            .ok_or(SelectionError::UnknownPreset)?
            .requirements
            .clone();
        self.select_present_with_requirements(preset_name, &requirements, asset, availability, now)
    }

    pub fn select_present_with_requirements(
        &self,
        preset_name: &str,
        requirements: &PresentationRequirements,
        asset: &MediaAsset,
        availability: &AvailabilitySnapshot,
        now: DateTime<Utc>,
    ) -> Result<SelectionReport, SelectionError> {
        if availability.registry_generation != self.generation {
            return Err(SelectionError::GenerationMismatch);
        }
        let preset = self
            .presets
            .get(preset_name)
            .ok_or(SelectionError::UnknownPreset)?;
        let validated_requirements = PresentationRequirements::new(
            requirements.accepted_media_types.clone(),
            requirements.finite,
            requirements.random_access,
            requirements.reconnect,
            requirements.minimum_lifetime_seconds,
        )
        .map_err(|_| SelectionError::InvalidRequirements)?;
        if &validated_requirements != requirements {
            return Err(SelectionError::InvalidRequirements);
        }
        let mut evaluations = Vec::with_capacity(preset.ordered_implementations.len());
        let mut eligible = Vec::new();

        for (preset_order, implementation_id) in preset.ordered_implementations.iter().enumerate() {
            let key = self
                .bindings_by_implementation
                .get(implementation_id)
                .ok_or(SelectionError::SnapshotInvariant)?;
            let descriptor = self
                .descriptors
                .get(key)
                .ok_or(SelectionError::SnapshotInvariant)?;
            let ImplementationDescriptor::Present(descriptor) = descriptor else {
                return Err(SelectionError::SnapshotInvariant);
            };
            let mut reasons = BTreeSet::new();
            match availability.status(key) {
                Some(AvailabilityStatus::Available) => {}
                Some(AvailabilityStatus::Unavailable) | None => {
                    reasons.insert(RejectionReason::Unavailable);
                }
                Some(AvailabilityStatus::Quarantined) => {
                    reasons.insert(RejectionReason::Quarantined);
                }
            }
            reasons.extend(descriptor.input_contract.rejection_reasons(asset, now));
            let guarantee_facts = descriptor.guarantee_basis.facts(asset, now);
            if let Some(facts) = &guarantee_facts {
                reasons.extend(facts.requirement_failures(&validated_requirements));
            } else {
                reasons.insert(RejectionReason::InputCapsUnsupported);
            }
            let reasons = reasons.into_iter().collect::<Vec<_>>();
            if reasons.is_empty() {
                let media_type = guarantee_facts
                    .as_ref()
                    .and_then(|facts| facts.selected_media_type(&validated_requirements))
                    .ok_or(SelectionError::SnapshotInvariant)?;
                eligible.push((preset_order, key.clone(), media_type));
            }
            evaluations.push(CandidateEvaluation {
                descriptor: key.clone(),
                preset_order,
                rejection_reasons: reasons,
            });
        }

        eligible.sort_by_key(|candidate| candidate.0);
        let selected = eligible
            .first()
            .and_then(|(_preset_order, key, media_type)| {
                let ImplementationDescriptor::Present(descriptor) = self.descriptors.get(key)?
                else {
                    return None;
                };
                Some(SealedSelection {
                    descriptor: key.clone(),
                    capability: descriptor.common.capability.clone(),
                    requirements: validated_requirements.clone(),
                    media_type: media_type.clone(),
                    registry_generation: self.generation.clone(),
                    availability_generation: availability.generation,
                    reason: SelectionReason::PresetOrder,
                    selected_asset: asset.clone(),
                })
            });

        Ok(SelectionReport {
            selected,
            evaluations,
        })
    }

    pub(crate) fn seal_present_invocation(
        &self,
        selection: &SealedSelection,
        availability: &AvailabilitySnapshot,
        context: &RequestContext,
    ) -> Result<SealedPresentInvocation, InvocationGrantError> {
        if selection.registry_generation != self.generation
            || availability.registry_generation != self.generation
            || selection.availability_generation != availability.generation
            || context.registry_generation != selection.registry_generation
            || context.availability_generation != selection.availability_generation
        {
            return Err(InvocationGrantError::GenerationMismatch);
        }
        let descriptor = self
            .descriptors
            .get(&selection.descriptor)
            .ok_or(InvocationGrantError::SelectionBindingMismatch)?;
        let binding = self
            .bindings
            .get(&selection.descriptor)
            .filter(|binding| binding.enabled)
            .ok_or(InvocationGrantError::SelectionBindingMismatch)?;
        if descriptor.common().capability != selection.capability
            || descriptor.common().hosting != binding.hosting.kind()
        {
            return Err(InvocationGrantError::SelectionBindingMismatch);
        }
        if availability.status(&selection.descriptor) != Some(AvailabilityStatus::Available) {
            return Err(InvocationGrantError::Unavailable);
        }
        if selection.selected_asset.auth_scope_digest != context.auth_scope_digest
            || selection
                .selected_asset
                .representations
                .iter()
                .any(|representation| !context.vault.owns_source(&representation.locator))
        {
            return Err(InvocationGrantError::SelectionAssetMismatch);
        }
        let target = match &binding.hosting {
            HostingBinding::Builtin { entrypoint } => SealedInvocationTarget::Builtin {
                entrypoint: entrypoint.clone(),
            },
            HostingBinding::Rpc {
                endpoint_origin, ..
            } => SealedInvocationTarget::Rpc {
                endpoint_origin: endpoint_origin.clone(),
            },
        };
        let effect_grants = EffectSet::from_effects(
            binding
                .effect_grants
                .iter()
                .filter(|effect| context.effect_grants.contains(*effect)),
        );
        if !effect_grants.is_superset(&descriptor.common().required_effects) {
            return Err(InvocationGrantError::EffectDenied);
        }
        Ok(SealedPresentInvocation {
            selection: selection.clone(),
            grant: SealedInvocationGrant {
                descriptor: selection.descriptor.clone(),
                target,
                registry_generation: self.generation.clone(),
                availability_generation: availability.generation,
                request_scope: context.vault.scope(),
                requirements_digest: requirements_digest(&selection.requirements),
                required_effects: descriptor.common().required_effects.clone(),
                effect_grants,
                selected_asset: selection.selected_asset.clone(),
            },
        })
    }
}

fn validate_trusted_artifact_closure(
    definitions: &BTreeMap<CapabilityKey, CapabilityDefinition>,
    descriptors: &BTreeMap<DescriptorKey, ImplementationDescriptor>,
    records: &BTreeMap<String, ConformanceRecord>,
    trust_store: &TrustStore,
) -> Result<(), RegistryBuildError> {
    let referenced_definitions = descriptors
        .values()
        .map(|descriptor| &descriptor.common().capability)
        .collect::<BTreeSet<_>>();
    for key in definitions.keys() {
        if !referenced_definitions.contains(key) {
            return Err(RegistryBuildError::UnreferencedDefinition(key.clone()));
        }
    }

    let referenced_records = descriptors
        .values()
        .map(|descriptor| descriptor.common().conformance_record_digest.as_str())
        .collect::<BTreeSet<_>>();
    for (digest, record) in records {
        if !trust_store.trusts(record) {
            return Err(RegistryBuildError::UntrustedConformanceRecord(
                digest.clone(),
            ));
        }
        if !referenced_records.contains(digest.as_str()) {
            return Err(RegistryBuildError::UnreferencedConformanceRecord(
                digest.clone(),
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum RejectionReason {
    TrustMismatch,
    ContractMismatch,
    HostingUnsupported,
    EffectDenied,
    InputCapsUnsupported,
    MediaTypeUnsatisfied,
    FiniteUnsatisfied,
    RandomAccessUnsatisfied,
    ReconnectUnsatisfied,
    LifetimeUnsatisfied,
    Expired,
    Unavailable,
    Quarantined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum SelectionReason {
    PresetOrder,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateEvaluation {
    pub descriptor: DescriptorKey,
    pub preset_order: usize,
    pub rejection_reasons: Vec<RejectionReason>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct SealedSelection {
    descriptor: DescriptorKey,
    capability: CapabilityKey,
    requirements: PresentationRequirements,
    media_type: String,
    registry_generation: RegistryGeneration,
    availability_generation: AvailabilityGeneration,
    reason: SelectionReason,
    selected_asset: MediaAsset,
}

impl fmt::Debug for SealedSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedSelection")
            .field("descriptor", &self.descriptor)
            .field("capability", &self.capability)
            .field("requirements", &self.requirements)
            .field("media_type", &self.media_type)
            .field("registry_generation", &self.registry_generation)
            .field("availability_generation", &self.availability_generation)
            .field("reason", &self.reason)
            .field("selected_asset", &"<sealed>")
            .finish()
    }
}

impl SealedSelection {
    pub fn descriptor(&self) -> &DescriptorKey {
        &self.descriptor
    }

    pub fn capability(&self) -> &CapabilityKey {
        &self.capability
    }

    pub fn requirements(&self) -> &PresentationRequirements {
        &self.requirements
    }

    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    pub fn registry_generation(&self) -> &RegistryGeneration {
        &self.registry_generation
    }

    pub fn availability_generation(&self) -> AvailabilityGeneration {
        self.availability_generation
    }

    pub fn reason(&self) -> SelectionReason {
        self.reason
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionReport {
    pub selected: Option<SealedSelection>,
    pub evaluations: Vec<CandidateEvaluation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionError {
    UnknownPreset,
    InvalidRequirements,
    GenerationMismatch,
    SnapshotInvariant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AvailabilityStatus {
    Available,
    Unavailable,
    Quarantined,
}

#[derive(Debug)]
struct AvailabilityInner {
    generation: AvailabilityGeneration,
    statuses: BTreeMap<DescriptorKey, AvailabilityStatus>,
}

#[derive(Debug)]
pub struct AvailabilityState {
    registry_generation: RegistryGeneration,
    inner: Mutex<AvailabilityInner>,
}

impl AvailabilityState {
    pub fn snapshot(&self) -> AvailabilitySnapshot {
        let inner = self.lock_inner();
        AvailabilitySnapshot {
            registry_generation: self.registry_generation.clone(),
            generation: inner.generation,
            statuses: Arc::new(inner.statuses.clone()),
        }
    }

    pub fn mark_unavailable(
        &self,
        descriptor: &DescriptorKey,
    ) -> Result<AvailabilityGeneration, AvailabilityError> {
        self.transition(descriptor, AvailabilityStatus::Unavailable)
    }

    pub fn mark_available(
        &self,
        descriptor: &DescriptorKey,
    ) -> Result<AvailabilityGeneration, AvailabilityError> {
        self.transition(descriptor, AvailabilityStatus::Available)
    }

    pub fn quarantine(
        &self,
        descriptor: &DescriptorKey,
    ) -> Result<AvailabilityGeneration, AvailabilityError> {
        self.transition(descriptor, AvailabilityStatus::Quarantined)
    }

    fn transition(
        &self,
        descriptor: &DescriptorKey,
        next: AvailabilityStatus,
    ) -> Result<AvailabilityGeneration, AvailabilityError> {
        let mut inner = self.lock_inner();
        let current = inner
            .statuses
            .get(descriptor)
            .copied()
            .ok_or(AvailabilityError::UnknownDescriptor)?;
        if current == AvailabilityStatus::Quarantined && next != AvailabilityStatus::Quarantined {
            return Err(AvailabilityError::RevisionQuarantined);
        }
        if current != next {
            inner.statuses.insert(descriptor.clone(), next);
            inner.generation = inner.generation.next();
        }
        Ok(inner.generation)
    }

    fn lock_inner(&self) -> MutexGuard<'_, AvailabilityInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AvailabilitySnapshot {
    registry_generation: RegistryGeneration,
    generation: AvailabilityGeneration,
    statuses: Arc<BTreeMap<DescriptorKey, AvailabilityStatus>>,
}

impl AvailabilitySnapshot {
    pub fn registry_generation(&self) -> &RegistryGeneration {
        &self.registry_generation
    }

    pub fn generation(&self) -> AvailabilityGeneration {
        self.generation
    }

    pub fn status(&self, descriptor: &DescriptorKey) -> Option<AvailabilityStatus> {
        self.statuses.get(descriptor).copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AvailabilityError {
    UnknownDescriptor,
    RevisionQuarantined,
}

fn normalize_definitions(
    values: Vec<CapabilityDefinition>,
    trust_store: &TrustStore,
) -> Result<BTreeMap<CapabilityKey, CapabilityDefinition>, RegistryBuildError> {
    let mut normalized = BTreeMap::new();
    for definition in values {
        validate_capability_definition(&definition, trust_store)?;
        let key = definition.key.clone();
        if normalized.insert(key.clone(), definition).is_some() {
            return Err(RegistryBuildError::DuplicateDefinition(key));
        }
    }
    Ok(normalized)
}

fn validate_capability_definition(
    definition: &CapabilityDefinition,
    trust_store: &TrustStore,
) -> Result<(), RegistryBuildError> {
    validate_trusted_identifier(&definition.key.contract_id)
        .map_err(|_| invalid("definition.contract_id"))?;
    if definition.key.major == 0 {
        return Err(invalid("definition.major"));
    }
    validate_sha256_digest(&definition.definition_digest)
        .map_err(|_| invalid("definition.definition_digest"))?;
    if definition.content_digest() != definition.definition_digest {
        return Err(RegistryBuildError::DefinitionDigestMismatch(
            definition.key.clone(),
        ));
    }
    if !trust_store
        .trusted_definition_digests
        .contains(&definition.definition_digest)
    {
        return Err(RegistryBuildError::DefinitionTrustMismatch(
            definition.key.clone(),
        ));
    }
    for (name, digest) in [
        (
            "definition.input_schema",
            &definition.input_schema_fingerprint,
        ),
        (
            "definition.output_schema",
            &definition.output_schema_fingerprint,
        ),
        (
            "definition.requirements_schema",
            &definition.requirements_schema_fingerprint,
        ),
        (
            "definition.guarantees_schema",
            &definition.guarantees_schema_fingerprint,
        ),
        (
            "definition.suite_digest",
            &definition.conformance_suite_digest,
        ),
    ] {
        validate_sha256_digest(digest).map_err(|_| invalid(name))?;
    }
    validate_trusted_identifier(&definition.conformance_suite_id)
        .map_err(|_| invalid("definition.conformance_suite_id"))?;
    if definition.error_contract.is_empty() {
        return Err(invalid("definition.error_contract"));
    }
    if definition.port == PortKind::Render && !definition.permitted_effects.is_empty() {
        return Err(invalid("definition.render_effects"));
    }
    Ok(())
}

fn normalize_descriptors(
    values: Vec<ImplementationDescriptor>,
) -> Result<BTreeMap<DescriptorKey, ImplementationDescriptor>, RegistryBuildError> {
    let mut normalized = BTreeMap::new();
    for descriptor in values {
        validate_descriptor_shape(&descriptor)?;
        let key = descriptor.common().key();
        if normalized.insert(key.clone(), descriptor).is_some() {
            return Err(RegistryBuildError::DuplicateDescriptor(key));
        }
    }
    Ok(normalized)
}

fn validate_descriptor_shape(
    descriptor: &ImplementationDescriptor,
) -> Result<(), RegistryBuildError> {
    let common = descriptor.common();
    validate_trusted_identifier(&common.implementation_id)
        .map_err(|_| invalid("descriptor.implementation_id"))?;
    validate_revision(&common.revision).map_err(|_| invalid("descriptor.revision"))?;
    validate_trusted_identifier(&common.capability.contract_id)
        .map_err(|_| invalid("descriptor.capability"))?;
    for (name, digest) in [
        ("descriptor.artifact_digest", &common.artifact_digest),
        ("descriptor.definition_digest", &common.definition_digest),
        ("descriptor.input_schema", &common.input_schema_fingerprint),
        (
            "descriptor.output_schema",
            &common.output_schema_fingerprint,
        ),
        (
            "descriptor.conformance_record_digest",
            &common.conformance_record_digest,
        ),
    ] {
        validate_sha256_digest(digest).map_err(|_| invalid(name))?;
    }
    match descriptor {
        ImplementationDescriptor::Resolve(descriptor) => {
            if descriptor.accepted_resource_schemes.is_empty()
                || descriptor.produced_evidence_methods.is_empty()
            {
                return Err(invalid("descriptor.resolve_caps"));
            }
        }
        ImplementationDescriptor::Present(descriptor) => {
            let contract = &descriptor.input_contract;
            if contract.minimum_representations == 0
                || contract.minimum_representations > contract.maximum_representations
                || contract.maximum_representations > MAX_REPRESENTATIONS
                || contract.aggregate_required_streams.is_empty()
                || matches!(
                    contract.source_facts.stable_lifetime,
                    SourceLifetimeRequirement::AtLeastSeconds(seconds)
                        if seconds > MAX_MINIMUM_LIFETIME_SECONDS
                )
            {
                return Err(invalid("descriptor.present_caps"));
            }
            match &descriptor.guarantee_basis {
                PresentGuaranteeBasis::Conformance(guarantees) => {
                    if guarantees.media_types.is_empty() {
                        return Err(invalid("descriptor.produced_media_type"));
                    }
                    for media_type in &guarantees.media_types {
                        let normalized = normalize_media_type(media_type)
                            .map_err(|_| invalid("descriptor.produced_media_type"))?;
                        if normalized != *media_type {
                            return Err(invalid("descriptor.produced_media_type"));
                        }
                    }
                }
                PresentGuaranteeBasis::PreserveSoleSource => {
                    if contract.minimum_representations != 1
                        || contract.maximum_representations != 1
                    {
                        return Err(invalid("descriptor.preserve_source_count"));
                    }
                }
            }
        }
        ImplementationDescriptor::Render(descriptor) => {
            if descriptor.accepted_media_types.is_empty() || descriptor.delivery_kinds.is_empty() {
                return Err(invalid("descriptor.render_caps"));
            }
            if !descriptor.common.required_effects.is_empty() {
                return Err(invalid("descriptor.render_effects"));
            }
            for media_type in &descriptor.accepted_media_types {
                let normalized = normalize_media_type(media_type)
                    .map_err(|_| invalid("descriptor.accepted_media_type"))?;
                if normalized != *media_type {
                    return Err(invalid("descriptor.accepted_media_type"));
                }
            }
        }
    }
    Ok(())
}

fn normalize_records(
    values: Vec<ConformanceRecord>,
) -> Result<BTreeMap<String, ConformanceRecord>, RegistryBuildError> {
    let mut normalized = BTreeMap::new();
    for record in values {
        validate_sha256_digest(&record.record_digest)
            .map_err(|_| invalid("record.record_digest"))?;
        validate_sha256_digest(&record.descriptor_digest)
            .map_err(|_| invalid("record.descriptor_digest"))?;
        for (name, digest) in [
            ("record.definition_digest", &record.definition_digest),
            (
                "record.requirements_schema",
                &record.requirements_schema_fingerprint,
            ),
            (
                "record.guarantees_schema",
                &record.guarantees_schema_fingerprint,
            ),
        ] {
            validate_sha256_digest(digest).map_err(|_| invalid(name))?;
        }
        match &record.trust_proof {
            RecordTrustProof::Allowlisted => {}
            RecordTrustProof::Signed {
                signer_id,
                signature_digest,
            } => {
                validate_trusted_identifier(signer_id).map_err(|_| invalid("record.signer_id"))?;
                validate_sha256_digest(signature_digest)
                    .map_err(|_| invalid("record.signature_digest"))?;
            }
        }
        if record.content_digest() != record.record_digest {
            return Err(RegistryBuildError::ConformanceRecordMismatch(
                DescriptorKey {
                    implementation_id: record.implementation_id.clone(),
                    revision: record.revision.clone(),
                },
            ));
        }
        if normalized
            .insert(record.record_digest.clone(), record.clone())
            .is_some()
        {
            return Err(RegistryBuildError::DuplicateConformanceRecord(
                record.record_digest,
            ));
        }
    }
    Ok(normalized)
}

fn validate_descriptor(
    key: &DescriptorKey,
    descriptor: &ImplementationDescriptor,
    definitions: &BTreeMap<CapabilityKey, CapabilityDefinition>,
    records: &BTreeMap<String, ConformanceRecord>,
    trust_store: &TrustStore,
) -> Result<(), RegistryBuildError> {
    let common = descriptor.common();
    let definition = definitions
        .get(&common.capability)
        .ok_or_else(|| RegistryBuildError::MissingDefinition(key.clone()))?;
    if definition.port != descriptor.port()
        || definition.definition_digest != common.definition_digest
        || definition.input_schema_fingerprint != common.input_schema_fingerprint
        || definition.output_schema_fingerprint != common.output_schema_fingerprint
        || !definition
            .permitted_effects
            .is_superset(&common.required_effects)
    {
        return Err(RegistryBuildError::ContractMismatch(key.clone()));
    }
    let record = records
        .get(&common.conformance_record_digest)
        .ok_or_else(|| RegistryBuildError::MissingConformanceRecord(key.clone()))?;
    if record.descriptor_digest != descriptor.descriptor_digest()
        || record.implementation_id != common.implementation_id
        || record.revision != common.revision
        || record.artifact_digest != common.artifact_digest
        || record.capability != common.capability
        || record.definition_digest != definition.definition_digest
        || record.port != descriptor.port()
        || record.input_schema_fingerprint != common.input_schema_fingerprint
        || record.output_schema_fingerprint != common.output_schema_fingerprint
        || record.requirements_schema_fingerprint != definition.requirements_schema_fingerprint
        || record.guarantees_schema_fingerprint != definition.guarantees_schema_fingerprint
        || record.entailment_rule != definition.entailment_rule
        || record.conformance_suite_id != definition.conformance_suite_id
        || record.conformance_suite_digest != definition.conformance_suite_digest
    {
        return Err(RegistryBuildError::ConformanceRecordMismatch(key.clone()));
    }
    if !trust_store.trusts(record) {
        return Err(RegistryBuildError::TrustMismatch(key.clone()));
    }
    Ok(())
}

type NormalizedBindings = (
    BTreeMap<DescriptorKey, DeploymentBinding>,
    BTreeMap<String, DescriptorKey>,
);

fn normalize_bindings(
    values: Vec<DeploymentBinding>,
    descriptors: &BTreeMap<DescriptorKey, ImplementationDescriptor>,
    definitions: &BTreeMap<CapabilityKey, CapabilityDefinition>,
) -> Result<NormalizedBindings, RegistryBuildError> {
    let mut normalized = BTreeMap::new();
    let mut by_implementation = BTreeMap::new();
    for binding in values {
        let descriptor = descriptors
            .get(&binding.descriptor)
            .ok_or_else(|| RegistryBuildError::MissingDescriptor(binding.descriptor.clone()))?;
        if descriptor.common().hosting != binding.hosting.kind() {
            return Err(RegistryBuildError::HostingUnsupported(
                binding.descriptor.clone(),
            ));
        }
        match &binding.hosting {
            HostingBinding::Builtin { entrypoint } => {
                validate_trusted_identifier(entrypoint)
                    .map_err(|_| invalid("binding.builtin_entrypoint"))?;
            }
            HostingBinding::Rpc {
                endpoint_origin, ..
            } => {
                let parsed = Url::parse(endpoint_origin)
                    .map_err(|_| invalid("binding.rpc_endpoint_origin"))?;
                let loopback = match parsed.host() {
                    Some(Host::Domain("localhost")) => true,
                    Some(Host::Ipv4(address)) => address.is_loopback(),
                    Some(Host::Ipv6(address)) => address.is_loopback(),
                    _ => false,
                };
                if !matches!(parsed.scheme(), "http" | "https")
                    || (parsed.scheme() == "http" && !loopback)
                    || parsed.host().is_none()
                    || !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.query().is_some()
                    || parsed.fragment().is_some()
                    || parsed.origin().ascii_serialization() != *endpoint_origin
                {
                    return Err(invalid("binding.rpc_endpoint_origin"));
                }
            }
        }
        if !binding
            .effect_grants
            .is_superset(&descriptor.common().required_effects)
            || !definitions
                .get(&descriptor.common().capability)
                .is_some_and(|definition| {
                    definition
                        .permitted_effects
                        .is_superset(&binding.effect_grants)
                })
        {
            return Err(RegistryBuildError::EffectDenied(binding.descriptor.clone()));
        }
        if normalized
            .insert(binding.descriptor.clone(), binding.clone())
            .is_some()
        {
            return Err(RegistryBuildError::DuplicateBinding(binding.descriptor));
        }
        if binding.enabled
            && by_implementation
                .insert(
                    binding.descriptor.implementation_id.clone(),
                    binding.descriptor.clone(),
                )
                .is_some()
        {
            return Err(RegistryBuildError::DuplicateBoundImplementation(
                binding.descriptor.implementation_id,
            ));
        }
    }
    Ok((normalized, by_implementation))
}

fn normalize_presets(
    values: Vec<Preset>,
    descriptors: &BTreeMap<DescriptorKey, ImplementationDescriptor>,
    bindings: &BTreeMap<DescriptorKey, DeploymentBinding>,
    bindings_by_implementation: &BTreeMap<String, DescriptorKey>,
) -> Result<BTreeMap<String, Preset>, RegistryBuildError> {
    let mut normalized = BTreeMap::new();
    for preset in values {
        validate_trusted_identifier(&preset.name)
            .map_err(|_| RegistryBuildError::InvalidPreset(preset.name.clone()))?;
        if preset.ordered_implementations.is_empty()
            || preset
                .ordered_implementations
                .iter()
                .collect::<BTreeSet<_>>()
                .len()
                != preset.ordered_implementations.len()
        {
            return Err(RegistryBuildError::InvalidPreset(preset.name));
        }
        let normalized_requirements = PresentationRequirements::new(
            preset.requirements.accepted_media_types.clone(),
            preset.requirements.finite,
            preset.requirements.random_access,
            preset.requirements.reconnect,
            preset.requirements.minimum_lifetime_seconds,
        )
        .map_err(|_| RegistryBuildError::InvalidPreset(preset.name.clone()))?;
        if normalized_requirements != preset.requirements {
            return Err(RegistryBuildError::InvalidPreset(preset.name));
        }
        for implementation_id in &preset.ordered_implementations {
            let Some(key) = bindings_by_implementation.get(implementation_id) else {
                return Err(RegistryBuildError::InvalidPreset(preset.name));
            };
            if !bindings.get(key).is_some_and(|binding| binding.enabled)
                || !matches!(
                    descriptors.get(key),
                    Some(ImplementationDescriptor::Present(_))
                )
            {
                return Err(RegistryBuildError::InvalidPreset(preset.name));
            }
        }
        let viable = preset
            .ordered_implementations
            .iter()
            .any(|implementation_id| {
                let Some(key) = bindings_by_implementation.get(implementation_id) else {
                    return false;
                };
                if !bindings.get(key).is_some_and(|binding| binding.enabled) {
                    return false;
                }
                let Some(ImplementationDescriptor::Present(descriptor)) = descriptors.get(key)
                else {
                    return false;
                };
                descriptor
                    .guarantee_basis
                    .can_potentially_satisfy(&preset.requirements)
            });
        if !viable {
            return Err(RegistryBuildError::PresetHasNoCandidate(preset.name));
        }
        if normalized
            .insert(preset.name.clone(), preset.clone())
            .is_some()
        {
            return Err(RegistryBuildError::DuplicatePreset(preset.name));
        }
    }
    Ok(normalized)
}

fn invalid(field: &'static str) -> RegistryBuildError {
    RegistryBuildError::InvalidTrustedValue { field }
}

fn materialization_denied(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::EffectDenied)
        .with_safe_detail("source materialization was denied")
        .with_private_diagnostic(private_diagnostic)
}

fn materialization_contract_violation(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::ContractViolation)
        .with_safe_detail("source materialization contract was violated")
        .with_private_diagnostic(private_diagnostic)
}

fn requirements_digest(requirements: &PresentationRequirements) -> String {
    let mut canonical = CanonicalDigest::new("presentation-requirements/1");
    encode_requirements(&mut canonical, requirements);
    canonical.finish()
}

fn calculate_registry_generation(
    definitions: &BTreeMap<CapabilityKey, CapabilityDefinition>,
    descriptors: &BTreeMap<DescriptorKey, ImplementationDescriptor>,
    records: &BTreeMap<String, ConformanceRecord>,
    bindings: &BTreeMap<DescriptorKey, DeploymentBinding>,
    presets: &BTreeMap<String, Preset>,
) -> RegistryGeneration {
    let mut canonical = CanonicalDigest::new("stream-prism-registry/1");
    for definition in definitions.values() {
        canonical.field("item", "definition");
        encode_definition(&mut canonical, definition);
    }
    for descriptor in descriptors.values() {
        canonical.field("item", "descriptor");
        encode_descriptor(&mut canonical, descriptor, true);
    }
    for record in records.values() {
        canonical.field("item", "record");
        canonical.field("record_digest", &record.record_digest);
        canonical.field("trust_proof", trust_proof_name(&record.trust_proof));
        match &record.trust_proof {
            RecordTrustProof::Allowlisted => {}
            RecordTrustProof::Signed {
                signer_id,
                signature_digest,
            } => {
                canonical.field("signer_id", signer_id);
                canonical.field("signature_digest", signature_digest);
            }
        }
    }
    for binding in bindings.values() {
        canonical.field("item", "binding");
        encode_descriptor_key(&mut canonical, &binding.descriptor);
        canonical.field("enabled", bool_name(binding.enabled));
        canonical.field("hosting", hosting_name(binding.hosting.kind()));
        match &binding.hosting {
            HostingBinding::Builtin { entrypoint } => canonical.field("entrypoint", entrypoint),
            HostingBinding::Rpc {
                endpoint_origin,
                secret_ref,
            } => {
                canonical.field("endpoint_origin", endpoint_origin);
                canonical.field("secret_ref", secret_ref.as_deref().unwrap_or(""));
            }
        }
        encode_effects(&mut canonical, &binding.effect_grants);
        canonical.field("order", &binding.order.to_string());
    }
    for preset in presets.values() {
        canonical.field("item", "preset");
        canonical.field("name", &preset.name);
        encode_requirements(&mut canonical, &preset.requirements);
        for implementation in &preset.ordered_implementations {
            canonical.field("implementation", implementation);
        }
    }
    RegistryGeneration::from_digest(canonical.finish())
}

fn encode_definition(canonical: &mut CanonicalDigest, definition: &CapabilityDefinition) {
    canonical.field("definition_digest", &definition.definition_digest);
    encode_definition_content(canonical, definition);
}

fn encode_definition_content(canonical: &mut CanonicalDigest, definition: &CapabilityDefinition) {
    canonical.field("provenance", provenance_name(definition.provenance));
    encode_capability_key(canonical, &definition.key);
    canonical.field("port", port_name(definition.port));
    canonical.field("input_schema", &definition.input_schema_fingerprint);
    canonical.field("output_schema", &definition.output_schema_fingerprint);
    canonical.field(
        "requirements_schema",
        &definition.requirements_schema_fingerprint,
    );
    canonical.field(
        "guarantees_schema",
        &definition.guarantees_schema_fingerprint,
    );
    canonical.field(
        "entailment_rule",
        entailment_rule_name(definition.entailment_rule),
    );
    encode_effects(canonical, &definition.permitted_effects);
    for error in &definition.error_contract {
        canonical.field("error", error_name(*error));
    }
    canonical.field("suite_id", &definition.conformance_suite_id);
    canonical.field("suite_digest", &definition.conformance_suite_digest);
}

fn encode_descriptor(
    canonical: &mut CanonicalDigest,
    descriptor: &ImplementationDescriptor,
    include_record_digest: bool,
) {
    let common = descriptor.common();
    canonical.field("implementation_id", &common.implementation_id);
    canonical.field("revision", &common.revision);
    canonical.field("artifact_digest", &common.artifact_digest);
    encode_capability_key(canonical, &common.capability);
    canonical.field("definition_digest", &common.definition_digest);
    canonical.field("port", port_name(descriptor.port()));
    canonical.field("input_schema", &common.input_schema_fingerprint);
    canonical.field("output_schema", &common.output_schema_fingerprint);
    encode_effects(canonical, &common.required_effects);
    canonical.field("hosting", hosting_name(common.hosting));
    if include_record_digest {
        canonical.field("record_digest", &common.conformance_record_digest);
    }
    match descriptor {
        ImplementationDescriptor::Resolve(descriptor) => {
            for scheme in &descriptor.accepted_resource_schemes {
                canonical.field("resource_scheme", scheme);
            }
            for method in &descriptor.produced_evidence_methods {
                canonical.field("evidence_method", evidence_method_name(*method));
            }
        }
        ImplementationDescriptor::Present(descriptor) => {
            canonical.field(
                "minimum_representations",
                &descriptor
                    .input_contract
                    .minimum_representations
                    .to_string(),
            );
            canonical.field(
                "maximum_representations",
                &descriptor
                    .input_contract
                    .maximum_representations
                    .to_string(),
            );
            encode_streams(
                canonical,
                &descriptor.input_contract.aggregate_required_streams,
            );
            encode_source_fact_requirements(canonical, &descriptor.input_contract.source_facts);
            match &descriptor.guarantee_basis {
                PresentGuaranteeBasis::Conformance(guarantees) => {
                    canonical.field("guarantee_basis", "conformance");
                    for media_type in &guarantees.media_types {
                        canonical.field("media_type", media_type);
                    }
                    canonical.field("finite", bool_name(guarantees.finite));
                    canonical.field("random_access", bool_name(guarantees.random_access));
                    canonical.field("reconnect", bool_name(guarantees.reconnect));
                    match guarantees.stable_lifetime {
                        StableLifetimeClaim::AtLeastSeconds(seconds) => {
                            canonical.field("lifetime", "at-least");
                            canonical.field("lifetime_seconds", &seconds.to_string());
                        }
                        StableLifetimeClaim::Unbounded => canonical.field("lifetime", "unbounded"),
                    }
                }
                PresentGuaranteeBasis::PreserveSoleSource => {
                    canonical.field("guarantee_basis", "preserve-sole-source");
                }
            }
        }
        ImplementationDescriptor::Render(descriptor) => {
            for media_type in &descriptor.accepted_media_types {
                canonical.field("media_type", media_type);
            }
            for delivery in &descriptor.delivery_kinds {
                canonical.field("delivery", delivery_name(*delivery));
            }
        }
    }
}

fn encode_capability_key(canonical: &mut CanonicalDigest, key: &CapabilityKey) {
    canonical.field("contract_id", &key.contract_id);
    canonical.field("major", &key.major.to_string());
}

fn encode_descriptor_key(canonical: &mut CanonicalDigest, key: &DescriptorKey) {
    canonical.field("implementation_id", &key.implementation_id);
    canonical.field("revision", &key.revision);
}

fn encode_effects(canonical: &mut CanonicalDigest, effects: &EffectSet) {
    for effect in effects.iter() {
        canonical.field("effect", effect_name(effect));
    }
}

fn encode_streams(canonical: &mut CanonicalDigest, streams: &BTreeSet<StreamKind>) {
    for stream in streams {
        canonical.field("stream", stream_name(*stream));
    }
}

fn encode_requirements(canonical: &mut CanonicalDigest, requirements: &PresentationRequirements) {
    for media_type in &requirements.accepted_media_types {
        canonical.field("accepted_media_type", media_type);
    }
    canonical.field("finite", requirement_name(requirements.finite));
    canonical.field(
        "random_access",
        requirement_name(requirements.random_access),
    );
    canonical.field("reconnect", requirement_name(requirements.reconnect));
    canonical.field(
        "minimum_lifetime_seconds",
        &requirements.minimum_lifetime_seconds.to_string(),
    );
}

struct CanonicalDigest(Sha256);

impl CanonicalDigest {
    fn new(namespace: &str) -> Self {
        let mut digest = Sha256::new();
        update_length_prefixed(&mut digest, namespace.as_bytes());
        Self(digest)
    }

    fn field(&mut self, name: &str, value: &str) {
        update_length_prefixed(&mut self.0, name.as_bytes());
        update_length_prefixed(&mut self.0, value.as_bytes());
    }

    fn finish(self) -> String {
        format!("sha256:{:x}", self.0.finalize())
    }
}

fn update_length_prefixed(digest: &mut Sha256, value: &[u8]) {
    digest.update((value.len() as u64).to_be_bytes());
    digest.update(value);
}

fn port_name(value: PortKind) -> &'static str {
    value.contract_name()
}

fn hosting_name(value: HostingKind) -> &'static str {
    match value {
        HostingKind::Builtin => "builtin",
        HostingKind::Rpc => "rpc",
    }
}

fn provenance_name(value: DefinitionProvenance) -> &'static str {
    match value {
        DefinitionProvenance::CoreRelease => "core-release",
        DefinitionProvenance::OperatorTrustStore => "operator-trust-store",
    }
}

fn entailment_rule_name(value: EntailmentRule) -> &'static str {
    match value {
        EntailmentRule::PositiveRequirementsV1 => "positive-requirements.v1",
    }
}

fn encode_source_fact_requirements(
    canonical: &mut CanonicalDigest,
    requirements: &SourceFactRequirements,
) {
    canonical.field("source_finite", requirement_name(requirements.finite));
    canonical.field(
        "source_random_access",
        requirement_name(requirements.random_access),
    );
    canonical.field("source_reconnect", requirement_name(requirements.reconnect));
    canonical.field(
        "source_direct_delivery",
        requirement_name(requirements.direct_delivery),
    );
    canonical.field(
        "source_headerless",
        requirement_name(requirements.headerless),
    );
    match requirements.stable_lifetime {
        SourceLifetimeRequirement::Any => canonical.field("source_lifetime", "any"),
        SourceLifetimeRequirement::AtLeastSeconds(seconds) => {
            canonical.field("source_lifetime", "at-least");
            canonical.field("source_lifetime_seconds", &seconds.to_string());
        }
    }
}

fn trust_proof_name(value: &RecordTrustProof) -> &'static str {
    match value {
        RecordTrustProof::Allowlisted => "allowlisted",
        RecordTrustProof::Signed { .. } => "signed",
    }
}

fn bool_name(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn effect_name(value: Effect) -> &'static str {
    match value {
        Effect::Network => "network",
        Effect::Compute => "compute",
        Effect::Storage => "storage",
        Effect::Secret => "secret",
    }
}

fn error_name(value: PortErrorKind) -> &'static str {
    match value {
        PortErrorKind::InvalidInput => "invalid_input",
        PortErrorKind::NotFound => "not_found",
        PortErrorKind::NoMatchingImplementation => "no_matching_implementation",
        PortErrorKind::RequirementsUnsatisfied => "requirements_unsatisfied",
        PortErrorKind::Expired => "expired",
        PortErrorKind::UnauthorizedUpstream => "unauthorized_upstream",
        PortErrorKind::EffectDenied => "effect_denied",
        PortErrorKind::Overloaded => "overloaded",
        PortErrorKind::Unavailable => "unavailable",
        PortErrorKind::UpstreamFailure => "upstream_failure",
        PortErrorKind::DeadlineExceeded => "deadline_exceeded",
        PortErrorKind::ContractViolation => "contract_violation",
        PortErrorKind::Misconfigured => "misconfigured",
    }
}

fn evidence_method_name(value: EvidenceMethod) -> &'static str {
    match value {
        EvidenceMethod::TrustedFixture => "trusted_fixture",
        EvidenceMethod::WrapperContract => "wrapper_contract",
        EvidenceMethod::Probe => "probe",
        EvidenceMethod::SignedMetadata => "signed_metadata",
    }
}

fn stream_name(value: StreamKind) -> &'static str {
    match value {
        StreamKind::Audio => "audio",
        StreamKind::Video => "video",
    }
}

fn requirement_name(value: RequirementLevel) -> &'static str {
    match value {
        RequirementLevel::Any => "any",
        RequirementLevel::Required => "required",
    }
}

fn delivery_name(value: DeliveryRequirements) -> &'static str {
    match value {
        DeliveryRequirements::MetadataJson => "metadata_json",
        DeliveryRequirements::TemporaryRedirect => "temporary_redirect",
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::Duration;
    use url::Url;

    use super::*;
    use crate::domain::{
        CancellationToken, CapabilityEvidence, DurationState, IdempotencySeed, MediaStream,
        RequestVault, SourceCapabilities, SourceLeaseMaterial, SourceRepresentation, SupportState,
    };

    const INPUT: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const OUTPUT: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
    const REQ: &str = "sha256:3333333333333333333333333333333333333333333333333333333333333333";
    const GUAR: &str = "sha256:4444444444444444444444444444444444444444444444444444444444444444";
    const SUITE: &str = "sha256:5555555555555555555555555555555555555555555555555555555555555555";
    const ARTIFACT_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ARTIFACT_B: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn capability_key_for(contract_id: &str) -> CapabilityKey {
        CapabilityKey {
            contract_id: contract_id.into(),
            major: 1,
        }
    }

    fn definition() -> CapabilityDefinition {
        definition_for("media.presentation.hls.vod")
    }

    fn definition_for(contract_id: &str) -> CapabilityDefinition {
        let mut definition = CapabilityDefinition {
            definition_digest: INPUT.into(),
            provenance: DefinitionProvenance::CoreRelease,
            key: capability_key_for(contract_id),
            port: PortKind::Present,
            input_schema_fingerprint: INPUT.into(),
            output_schema_fingerprint: OUTPUT.into(),
            requirements_schema_fingerprint: REQ.into(),
            guarantees_schema_fingerprint: GUAR.into(),
            entailment_rule: EntailmentRule::PositiveRequirementsV1,
            permitted_effects: EffectSet::from_effects([
                Effect::Network,
                Effect::Compute,
                Effect::Storage,
                Effect::Secret,
            ]),
            error_contract: BTreeSet::from([
                PortErrorKind::RequirementsUnsatisfied,
                PortErrorKind::Unavailable,
                PortErrorKind::ContractViolation,
            ]),
            conformance_suite_id: "hls-vod.v1".into(),
            conformance_suite_digest: SUITE.into(),
        };
        definition.seal_content_digest();
        definition
    }

    fn descriptor(
        definition: &CapabilityDefinition,
        id: &str,
        artifact: &str,
        lifetime: u64,
    ) -> ImplementationDescriptor {
        ImplementationDescriptor::Present(PresentDescriptor {
            common: DescriptorCommon {
                implementation_id: id.into(),
                revision: "2.0.0+artifact".into(),
                artifact_digest: artifact.into(),
                capability: definition.key.clone(),
                definition_digest: definition.definition_digest.clone(),
                input_schema_fingerprint: INPUT.into(),
                output_schema_fingerprint: OUTPUT.into(),
                required_effects: EffectSet::from_effects([
                    Effect::Network,
                    Effect::Compute,
                    Effect::Storage,
                ]),
                hosting: HostingKind::Rpc,
                conformance_record_digest: INPUT.into(),
            },
            input_contract: PresentInputContract {
                minimum_representations: 1,
                maximum_representations: MAX_REPRESENTATIONS,
                aggregate_required_streams: BTreeSet::from([StreamKind::Audio, StreamKind::Video]),
                source_facts: SourceFactRequirements {
                    finite: RequirementLevel::Any,
                    random_access: RequirementLevel::Any,
                    reconnect: RequirementLevel::Any,
                    direct_delivery: RequirementLevel::Any,
                    headerless: RequirementLevel::Any,
                    stable_lifetime: SourceLifetimeRequirement::Any,
                },
            },
            guarantee_basis: PresentGuaranteeBasis::Conformance(ProducedGuarantees {
                media_types: BTreeSet::from(["application/vnd.apple.mpegurl".into()]),
                finite: true,
                random_access: true,
                reconnect: true,
                stable_lifetime: StableLifetimeClaim::AtLeastSeconds(lifetime),
            }),
        })
    }

    fn record_for(
        descriptor: &ImplementationDescriptor,
        definition: &CapabilityDefinition,
    ) -> ConformanceRecord {
        let common = descriptor.common();
        let mut record = ConformanceRecord {
            record_digest: INPUT.into(),
            descriptor_digest: descriptor.descriptor_digest(),
            implementation_id: common.implementation_id.clone(),
            revision: common.revision.clone(),
            artifact_digest: common.artifact_digest.clone(),
            capability: common.capability.clone(),
            definition_digest: definition.definition_digest.clone(),
            port: descriptor.port(),
            input_schema_fingerprint: common.input_schema_fingerprint.clone(),
            output_schema_fingerprint: common.output_schema_fingerprint.clone(),
            requirements_schema_fingerprint: definition.requirements_schema_fingerprint.clone(),
            guarantees_schema_fingerprint: definition.guarantees_schema_fingerprint.clone(),
            entailment_rule: definition.entailment_rule,
            conformance_suite_id: "hls-vod.v1".into(),
            conformance_suite_digest: SUITE.into(),
            trust_proof: RecordTrustProof::Allowlisted,
        };
        record.seal_content_digest();
        record
    }

    fn requirements() -> PresentationRequirements {
        PresentationRequirements::new(
            vec!["application/vnd.apple.mpegurl".into()],
            RequirementLevel::Required,
            RequirementLevel::Required,
            RequirementLevel::Required,
            3_600,
        )
        .expect("valid requirements")
    }

    fn request_context(
        vault: RequestVault,
        registry_generation: RegistryGeneration,
        availability_generation: AvailabilityGeneration,
        effect_grants: EffectSet,
    ) -> RequestContext {
        RequestContext {
            correlation_token: "registry-test".into(),
            idempotency_seed: IdempotencySeed::from_bytes([9; 32]),
            deadline: Utc::now() + Duration::seconds(30),
            cancellation: CancellationToken::default(),
            auth_scope_digest: GUAR.into(),
            effect_grants,
            registry_generation,
            availability_generation,
            vault,
        }
    }

    fn binding(descriptor: &ImplementationDescriptor, order: u32) -> DeploymentBinding {
        DeploymentBinding {
            descriptor: descriptor.common().key(),
            enabled: true,
            hosting: HostingBinding::Rpc {
                endpoint_origin: "https://presenter.example".into(),
                secret_ref: Some("env://PRESENTER_TOKEN".into()),
            },
            effect_grants: EffectSet::from_effects([
                Effect::Network,
                Effect::Compute,
                Effect::Storage,
            ]),
            order,
        }
    }

    fn build_input(ids: &[(&str, &str, u64)]) -> RegistryBuildInput {
        let definition = definition();
        let mut descriptors = ids
            .iter()
            .map(|(id, artifact, lifetime)| descriptor(&definition, id, artifact, *lifetime))
            .collect::<Vec<_>>();
        let records = descriptors
            .iter()
            .map(|descriptor| record_for(descriptor, &definition))
            .collect::<Vec<_>>();
        for (descriptor, record) in descriptors.iter_mut().zip(&records) {
            match descriptor {
                ImplementationDescriptor::Present(descriptor) => {
                    descriptor.common.conformance_record_digest = record.record_digest.clone();
                }
                _ => unreachable!("test descriptor is Present"),
            }
        }
        let bindings = descriptors
            .iter()
            .enumerate()
            .map(|(index, descriptor)| binding(descriptor, index as u32))
            .collect::<Vec<_>>();
        let ordered_implementations = ids.iter().map(|(id, _, _)| (*id).into()).collect();
        let trust_store = TrustStore {
            trusted_definition_digests: BTreeSet::from([definition.definition_digest.clone()]),
            allowlisted_record_digests: records
                .iter()
                .map(|record| record.record_digest.clone())
                .collect(),
            signed_record_attestations: BTreeSet::new(),
        };
        RegistryBuildInput {
            definitions: vec![definition],
            descriptors,
            conformance_records: records,
            bindings,
            presets: vec![Preset {
                name: "media-server".into(),
                requirements: requirements(),
                ordered_implementations,
            }],
            trust_store,
        }
    }

    fn reseal_descriptor_record(input: &mut RegistryBuildInput, index: usize) {
        let previous_digest = input.conformance_records[index].record_digest.clone();
        let mut record = record_for(&input.descriptors[index], &input.definitions[0]);
        let record_digest = record.record_digest.clone();
        input.descriptors[index]
            .common_mut()
            .conformance_record_digest = record_digest.clone();
        record.descriptor_digest = input.descriptors[index].descriptor_digest();
        record.seal_content_digest();
        input.descriptors[index]
            .common_mut()
            .conformance_record_digest = record.record_digest.clone();
        input
            .trust_store
            .allowlisted_record_digests
            .remove(&previous_digest);
        input
            .trust_store
            .allowlisted_record_digests
            .insert(record.record_digest.clone());
        input.conformance_records[index] = record;
    }

    fn preserve_source_input() -> RegistryBuildInput {
        let definition = definition_for("media.presentation.preserve");
        let mut descriptor = descriptor(&definition, "presenter.preserve", ARTIFACT_A, 7_200);
        let ImplementationDescriptor::Present(present) = &mut descriptor else {
            unreachable!("test descriptor is Present");
        };
        present.input_contract = PresentInputContract {
            minimum_representations: 1,
            maximum_representations: 1,
            aggregate_required_streams: BTreeSet::from([StreamKind::Audio, StreamKind::Video]),
            source_facts: SourceFactRequirements {
                finite: RequirementLevel::Any,
                random_access: RequirementLevel::Any,
                reconnect: RequirementLevel::Any,
                direct_delivery: RequirementLevel::Required,
                headerless: RequirementLevel::Required,
                stable_lifetime: SourceLifetimeRequirement::Any,
            },
        };
        present.guarantee_basis = PresentGuaranteeBasis::PreserveSoleSource;
        let mut record = record_for(&descriptor, &definition);
        descriptor.common_mut().conformance_record_digest = record.record_digest.clone();
        record.descriptor_digest = descriptor.descriptor_digest();
        record.seal_content_digest();
        descriptor.common_mut().conformance_record_digest = record.record_digest.clone();
        let binding = binding(&descriptor, 0);
        RegistryBuildInput {
            definitions: vec![definition.clone()],
            descriptors: vec![descriptor],
            conformance_records: vec![record.clone()],
            bindings: vec![binding],
            presets: vec![Preset {
                name: "preserve".into(),
                requirements: PresentationRequirements::new(
                    vec!["video/mp4".into()],
                    RequirementLevel::Required,
                    RequirementLevel::Required,
                    RequirementLevel::Required,
                    3_600,
                )
                .expect("valid requirements"),
                ordered_implementations: vec!["presenter.preserve".into()],
            }],
            trust_store: TrustStore {
                trusted_definition_digests: BTreeSet::from([definition.definition_digest]),
                allowlisted_record_digests: BTreeSet::from([record.record_digest]),
                signed_record_attestations: BTreeSet::new(),
            },
        }
    }

    fn builtin_preserve_source_input() -> RegistryBuildInput {
        let mut input = preserve_source_input();
        input.descriptors[0].common_mut().hosting = HostingKind::Builtin;
        input.descriptors[0].common_mut().required_effects = EffectSet::none();
        input.bindings[0].hosting = HostingBinding::Builtin {
            entrypoint: "direct".into(),
        };
        input.bindings[0].effect_grants = EffectSet::none();
        reseal_descriptor_record(&mut input, 0);
        input.bindings[0].descriptor = input.descriptors[0].common().key();
        input
    }

    fn representation(
        vault: &RequestVault,
        id: &str,
        streams: &[StreamKind],
        now: DateTime<Utc>,
    ) -> SourceRepresentation {
        representation_with_facts(
            vault,
            id,
            streams,
            Some("video/mp4".into()),
            Vec::new(),
            SourceCapabilities {
                duration: DurationState::Finite,
                random_access: SupportState::Supported,
                reconnect: SupportState::Supported,
                direct_delivery: SupportState::Unsupported,
                stable_lifetime: SourceStableLifetime::Until(now + Duration::hours(2)),
            },
        )
    }

    fn representation_with_facts(
        vault: &RequestVault,
        id: &str,
        streams: &[StreamKind],
        media_type: Option<String>,
        headers: Vec<(String, String)>,
        capabilities: SourceCapabilities,
    ) -> SourceRepresentation {
        let expires_at = match capabilities.stable_lifetime {
            SourceStableLifetime::Until(until) => Some(until),
            SourceStableLifetime::Unknown | SourceStableLifetime::Unbounded => None,
        };
        let issued = vault.issue_source(SourceLeaseMaterial {
            url: Url::parse("https://source.example/media").expect("test URL"),
            headers,
            expires_at,
            auth_scope_digest: GUAR.into(),
            source_origin: "https://source.example".into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        });
        SourceRepresentation {
            id: id.into(),
            locator: issued.locator,
            access: issued.access,
            media_type,
            streams: streams
                .iter()
                .map(|kind| MediaStream {
                    kind: *kind,
                    codec: None,
                })
                .collect(),
            capabilities,
            evidence: CapabilityEvidence {
                issuer_implementation_id: "resolver.youtube".into(),
                issuer_revision: "1.0.0".into(),
                method: EvidenceMethod::WrapperContract,
                digest: ARTIFACT_A.into(),
            },
        }
    }

    fn single_av_asset(now: DateTime<Utc>) -> MediaAsset {
        let vault = RequestVault::new();
        MediaAsset::new(
            "asset-single".into(),
            None,
            GUAR.into(),
            vec![representation(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                now,
            )],
        )
        .expect("valid asset")
    }

    fn split_asset(now: DateTime<Utc>) -> MediaAsset {
        let vault = RequestVault::new();
        MediaAsset::new(
            "asset-split".into(),
            None,
            GUAR.into(),
            vec![
                representation(&vault, "video", &[StreamKind::Video], now),
                representation(&vault, "audio", &[StreamKind::Audio], now),
            ],
        )
        .expect("valid asset")
    }

    #[test]
    fn registry_generation_is_stable_across_input_order() {
        let mut first = build_input(&[
            ("presenter.hls-a", ARTIFACT_A, 7_200),
            ("presenter.hls-b", ARTIFACT_B, 7_200),
        ]);
        let mut second = first.clone();
        second.descriptors.reverse();
        second.conformance_records.reverse();
        second.bindings.reverse();
        first.presets[0].ordered_implementations =
            vec!["presenter.hls-a".into(), "presenter.hls-b".into()];
        second.presets[0].ordered_implementations =
            first.presets[0].ordered_implementations.clone();

        let first = RegistrySnapshot::build(first).expect("valid registry");
        let second = RegistrySnapshot::build(second).expect("valid registry");
        assert_eq!(first.generation(), second.generation());
    }

    #[test]
    fn untrusted_record_is_rejected() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        input.trust_store.allowlisted_record_digests.clear();

        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::TrustMismatch(_))
        ));
    }

    #[test]
    fn rejects_untrusted_and_trusted_orphan_records() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        let mut orphan = input.conformance_records[0].clone();
        orphan.implementation_id = "presenter.orphan".into();
        orphan.revision = "9.9.9".into();
        orphan.seal_content_digest();
        let orphan_digest = orphan.record_digest.clone();
        input.conformance_records.push(orphan);

        assert!(matches!(
            RegistrySnapshot::build(input.clone()),
            Err(RegistryBuildError::UntrustedConformanceRecord(digest))
                if digest == orphan_digest
        ));

        input
            .trust_store
            .allowlisted_record_digests
            .insert(orphan_digest.clone());
        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::UnreferencedConformanceRecord(digest))
                if digest == orphan_digest
        ));
    }

    #[test]
    fn rejects_unbound_descriptors_and_unused_definitions() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        input.bindings.clear();
        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::UnreferencedDescriptor(_))
        ));

        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        let unused = definition_for("media.presentation.unused");
        input
            .trust_store
            .trusted_definition_digests
            .insert(unused.definition_digest.clone());
        input.definitions.push(unused);
        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::UnreferencedDefinition(_))
        ));
    }

    #[test]
    fn changed_definition_under_the_same_key_is_not_self_trusted() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        input.definitions[0]
            .error_contract
            .insert(PortErrorKind::DeadlineExceeded);
        input.definitions[0].seal_content_digest();

        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::DefinitionTrustMismatch(_))
        ));
    }

    #[test]
    fn binding_hosting_must_exactly_match_the_artifact_descriptor() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        input.bindings[0].hosting = HostingBinding::Builtin {
            entrypoint: "presenter.hls".into(),
        };

        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::HostingUnsupported(_))
        ));
    }

    #[test]
    fn binding_cannot_grant_effects_outside_the_trusted_definition() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        input.definitions[0].permitted_effects =
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]);
        input.definitions[0].seal_content_digest();
        input.trust_store.trusted_definition_digests =
            BTreeSet::from([input.definitions[0].definition_digest.clone()]);
        input.descriptors[0].common_mut().definition_digest =
            input.definitions[0].definition_digest.clone();
        input.bindings[0].effect_grants = EffectSet::from_effects([
            Effect::Network,
            Effect::Compute,
            Effect::Storage,
            Effect::Secret,
        ]);
        reseal_descriptor_record(&mut input, 0);

        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::EffectDenied(_))
        ));
    }

    #[test]
    fn invalid_representation_bounds_are_rejected() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        let ImplementationDescriptor::Present(descriptor) = &mut input.descriptors[0] else {
            panic!("test descriptor is Present");
        };
        descriptor.input_contract.minimum_representations = 2;
        descriptor.input_contract.maximum_representations = 1;

        assert!(matches!(
            RegistrySnapshot::build(input),
            Err(RegistryBuildError::InvalidTrustedValue {
                field: "descriptor.present_caps"
            })
        ));
    }

    #[test]
    fn operator_verified_signed_record_is_accepted() {
        let mut input = build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]);
        let signer_id = "release-signer".to_string();
        let signature_digest =
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_string();
        let record_digest = input.conformance_records[0].record_digest.clone();
        input.conformance_records[0].trust_proof = RecordTrustProof::Signed {
            signer_id: signer_id.clone(),
            signature_digest: signature_digest.clone(),
        };
        input.trust_store = TrustStore {
            trusted_definition_digests: input.trust_store.trusted_definition_digests.clone(),
            allowlisted_record_digests: BTreeSet::new(),
            signed_record_attestations: BTreeSet::from([SignedRecordAttestation {
                record_digest,
                signer_id,
                signature_digest,
            }]),
        };

        assert!(RegistrySnapshot::build(input).is_ok());
    }

    #[derive(Clone, Copy)]
    enum SourceFactCase {
        Finite,
        RandomAccess,
        Reconnect,
        DirectDelivery,
        Headerless,
        Lifetime,
    }

    fn source_fact_requirements(case: SourceFactCase) -> SourceFactRequirements {
        let mut requirements = SourceFactRequirements {
            finite: RequirementLevel::Any,
            random_access: RequirementLevel::Any,
            reconnect: RequirementLevel::Any,
            direct_delivery: RequirementLevel::Any,
            headerless: RequirementLevel::Any,
            stable_lifetime: SourceLifetimeRequirement::Any,
        };
        match case {
            SourceFactCase::Finite => requirements.finite = RequirementLevel::Required,
            SourceFactCase::RandomAccess => {
                requirements.random_access = RequirementLevel::Required;
            }
            SourceFactCase::Reconnect => requirements.reconnect = RequirementLevel::Required,
            SourceFactCase::DirectDelivery => {
                requirements.direct_delivery = RequirementLevel::Required;
            }
            SourceFactCase::Headerless => requirements.headerless = RequirementLevel::Required,
            SourceFactCase::Lifetime => {
                requirements.stable_lifetime = SourceLifetimeRequirement::AtLeastSeconds(3_600);
            }
        }
        requirements
    }

    fn source_fact_asset(
        case: SourceFactCase,
        violates_requirement: bool,
        now: DateTime<Utc>,
    ) -> MediaAsset {
        let mut headers = Vec::new();
        let mut capabilities = SourceCapabilities {
            duration: DurationState::Finite,
            random_access: SupportState::Supported,
            reconnect: SupportState::Supported,
            direct_delivery: SupportState::Supported,
            stable_lifetime: SourceStableLifetime::Until(now + Duration::hours(2)),
        };
        if violates_requirement {
            match case {
                SourceFactCase::Finite => capabilities.duration = DurationState::Unknown,
                SourceFactCase::RandomAccess => {
                    capabilities.random_access = SupportState::Unknown;
                }
                SourceFactCase::Reconnect => capabilities.reconnect = SupportState::Unknown,
                SourceFactCase::DirectDelivery => {
                    capabilities.direct_delivery = SupportState::Unsupported;
                }
                SourceFactCase::Headerless => {
                    headers.push(("Authorization".into(), "sentinel".into()));
                }
                SourceFactCase::Lifetime => {
                    capabilities.stable_lifetime =
                        SourceStableLifetime::Until(now + Duration::seconds(60));
                }
            }
        }

        let vault = RequestVault::new();
        MediaAsset::new(
            "asset-preflight".into(),
            None,
            GUAR.into(),
            vec![representation_with_facts(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                Some("video/mp4".into()),
                headers,
                capabilities,
            )],
        )
        .expect("valid asset")
    }

    fn assert_source_fact_preflight(case: SourceFactCase) {
        let mut input = build_input(&[
            ("presenter.strict", ARTIFACT_A, 7_200),
            ("presenter.fallback", ARTIFACT_B, 7_200),
        ]);
        let ImplementationDescriptor::Present(strict) = &mut input.descriptors[0] else {
            panic!("test descriptor is Present");
        };
        strict.input_contract.source_facts = source_fact_requirements(case);
        reseal_descriptor_record(&mut input, 0);
        let registry = RegistrySnapshot::build(input).expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();

        let rejected = registry
            .select_present(
                "media-server",
                &source_fact_asset(case, true, now),
                &availability,
                now,
            )
            .expect("selection report");
        assert_eq!(
            rejected.evaluations[0].rejection_reasons,
            vec![RejectionReason::InputCapsUnsupported]
        );
        assert_eq!(
            rejected.selected.as_ref().map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.fallback".into(),
                revision: "2.0.0+artifact".into(),
            })
        );

        let accepted = registry
            .select_present(
                "media-server",
                &source_fact_asset(case, false, now),
                &availability,
                now,
            )
            .expect("selection report");
        assert!(accepted.evaluations[0].rejection_reasons.is_empty());
        assert_eq!(
            accepted.selected.as_ref().map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.strict".into(),
                revision: "2.0.0+artifact".into(),
            })
        );
    }

    #[test]
    fn source_preflight_requires_finite_evidence() {
        assert_source_fact_preflight(SourceFactCase::Finite);
    }

    #[test]
    fn source_preflight_requires_random_access_evidence() {
        assert_source_fact_preflight(SourceFactCase::RandomAccess);
    }

    #[test]
    fn source_preflight_requires_reconnect_evidence() {
        assert_source_fact_preflight(SourceFactCase::Reconnect);
    }

    #[test]
    fn source_preflight_requires_direct_delivery_evidence() {
        assert_source_fact_preflight(SourceFactCase::DirectDelivery);
    }

    #[test]
    fn source_preflight_requires_headerless_access() {
        assert_source_fact_preflight(SourceFactCase::Headerless);
    }

    #[test]
    fn source_preflight_requires_sufficient_lifetime_evidence() {
        assert_source_fact_preflight(SourceFactCase::Lifetime);
    }

    #[test]
    fn preserve_sole_source_uses_the_same_positive_requirement_entailment() {
        let registry =
            RegistrySnapshot::build(preserve_source_input()).expect("valid preserve registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let vault = RequestVault::new();
        let mut asset = MediaAsset::new(
            "asset-preserve".into(),
            None,
            GUAR.into(),
            vec![representation_with_facts(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                Some("video/mp4".into()),
                Vec::new(),
                SourceCapabilities {
                    duration: DurationState::Finite,
                    random_access: SupportState::Supported,
                    reconnect: SupportState::Supported,
                    direct_delivery: SupportState::Supported,
                    stable_lifetime: SourceStableLifetime::Until(now + Duration::hours(2)),
                },
            )],
        )
        .expect("valid asset");

        let selected = registry
            .select_present("preserve", &asset, &availability, now)
            .expect("selection report")
            .selected
            .expect("preserved source satisfies requirements");
        assert_eq!(selected.media_type(), "video/mp4");

        asset.representations[0].capabilities.random_access = SupportState::Unknown;
        let rejected = registry
            .select_present("preserve", &asset, &availability, now)
            .expect("selection report");
        assert!(rejected.selected.is_none());
        assert!(rejected.evaluations[0]
            .rejection_reasons
            .contains(&RejectionReason::RandomAccessUnsatisfied));
    }

    #[test]
    fn source_lease_is_audience_neutral_and_grant_is_exact_and_generation_pinned() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let state = registry.availability_state();
        let availability = state.snapshot();
        let now = Utc::now();
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-grant".into(),
            None,
            GUAR.into(),
            vec![representation(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                now,
            )],
        )
        .expect("valid asset");
        let context = request_context(
            vault.clone(),
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
        );

        let selection = registry
            .select_present("media-server", &asset, &availability, now)
            .expect("selection report")
            .selected
            .expect("selection");
        let invocation = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("matching sealed invocation");
        assert_eq!(invocation.selection(), &selection);
        assert_eq!(
            invocation.requirements_digest(),
            requirements_digest(selection.requirements())
        );
        let expected_target = SealedInvocationTarget::Rpc {
            endpoint_origin: "https://presenter.example".into(),
        };
        let required_effects =
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]);
        let materializer = invocation
            .bind_materializer(selection.descriptor(), &expected_target, &required_effects)
            .expect("exact descriptor binding");
        let source = materializer
            .materialize_source(
                &asset,
                &asset.representations[0].locator,
                selection.requirements(),
                &EffectSet::from_effects([Effect::Network]),
                &context,
            )
            .expect("lease plus grant materializes source");
        assert_eq!(source.source_origin, "https://source.example");

        let mut mismatched = selection.clone();
        mismatched.descriptor.revision = "different-revision".into();
        assert!(matches!(
            registry.seal_present_invocation(&mismatched, &availability, &context),
            Err(InvocationGrantError::SelectionBindingMismatch)
        ));

        state
            .mark_unavailable(selection.descriptor())
            .expect("known descriptor");
        assert!(matches!(
            registry.seal_present_invocation(&selection, &state.snapshot(), &context),
            Err(InvocationGrantError::GenerationMismatch)
        ));
    }

    #[test]
    fn sealed_materializer_rejects_cross_request_requirements_generation_and_effect_changes() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-scope".into(),
            None,
            GUAR.into(),
            vec![representation(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                now,
            )],
        )
        .expect("valid asset");
        let context = request_context(
            vault,
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
        );
        let selection = registry
            .select_present("media-server", &asset, &availability, now)
            .expect("selection report")
            .selected
            .expect("selection");
        let expected_target = SealedInvocationTarget::Rpc {
            endpoint_origin: "https://presenter.example".into(),
        };
        let required_effects =
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]);
        let materializer = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_materializer(selection.descriptor(), &expected_target, &required_effects)
            .expect("bound materializer");

        let other_asset = MediaAsset::new(
            "asset-in-the-same-vault".into(),
            None,
            GUAR.into(),
            vec![representation(
                &context.vault,
                "other-audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                now,
            )],
        )
        .expect("second valid asset in the same request vault");
        assert_eq!(
            materializer
                .materialize_source(
                    &asset,
                    &other_asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Network]),
                    &context,
                )
                .expect_err("an unselected lease in the same vault must not be authorized")
                .kind(),
            PortErrorKind::EffectDenied
        );
        assert_eq!(
            materializer
                .materialize_source(
                    &other_asset,
                    &other_asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Network]),
                    &context,
                )
                .expect_err("selection for asset A must not authorize asset B in the same vault")
                .kind(),
            PortErrorKind::EffectDenied
        );

        let mut altered_asset = asset.clone();
        altered_asset.representations[0]
            .capabilities
            .direct_delivery = SupportState::Supported;
        assert_eq!(
            materializer
                .materialize_source(
                    &altered_asset,
                    &altered_asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Network]),
                    &context,
                )
                .expect_err("selected source facts cannot be strengthened after selection")
                .kind(),
            PortErrorKind::EffectDenied
        );

        let mut changed_requirements = selection.requirements().clone();
        changed_requirements.minimum_lifetime_seconds -= 1;
        assert_eq!(
            materializer
                .materialize_source(
                    &asset,
                    &asset.representations[0].locator,
                    &changed_requirements,
                    &EffectSet::from_effects([Effect::Network]),
                    &context,
                )
                .expect_err("requirements are selection-pinned")
                .kind(),
            PortErrorKind::EffectDenied
        );

        let other_context = request_context(
            RequestVault::new(),
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
        );
        assert_eq!(
            materializer
                .materialize_source(
                    &asset,
                    &asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Network]),
                    &other_context,
                )
                .expect_err("grant is bound to one request vault")
                .kind(),
            PortErrorKind::EffectDenied
        );

        let mut changed_generation = context.clone();
        changed_generation.availability_generation =
            changed_generation.availability_generation.next();
        assert_eq!(
            materializer
                .materialize_source(
                    &asset,
                    &asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Network]),
                    &changed_generation,
                )
                .expect_err("grant is generation-pinned")
                .kind(),
            PortErrorKind::EffectDenied
        );

        assert_eq!(
            materializer
                .materialize_source(
                    &asset,
                    &asset.representations[0].locator,
                    selection.requirements(),
                    &EffectSet::from_effects([Effect::Secret]),
                    &context,
                )
                .expect_err("source effects are grant-pinned")
                .kind(),
            PortErrorKind::EffectDenied
        );
    }

    #[test]
    fn sealed_invocation_rejects_target_and_required_effect_mismatch() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-binding".into(),
            None,
            GUAR.into(),
            vec![representation(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                now,
            )],
        )
        .expect("valid asset");
        let context = request_context(
            vault,
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
        );
        let selection = registry
            .select_present("media-server", &asset, &availability, now)
            .expect("selection report")
            .selected
            .expect("selection");

        let wrong_descriptor = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_materializer(
                &DescriptorKey {
                    implementation_id: "presenter.other".into(),
                    revision: selection.descriptor().revision.clone(),
                },
                &SealedInvocationTarget::Rpc {
                    endpoint_origin: "https://presenter.example".into(),
                },
                &EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
            )
            .expect_err("descriptor identity is exact");
        assert_eq!(wrong_descriptor, InvocationBindingError::Descriptor);

        let wrong_target = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_materializer(
                selection.descriptor(),
                &SealedInvocationTarget::Builtin {
                    entrypoint: "direct".into(),
                },
                &EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
            )
            .expect_err("target must match the Registry binding");
        assert_eq!(wrong_target, InvocationBindingError::Target);

        let wrong_effects = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_materializer(
                selection.descriptor(),
                &SealedInvocationTarget::Rpc {
                    endpoint_origin: "https://presenter.example".into(),
                },
                &EffectSet::from_effects([Effect::Network]),
            )
            .expect_err("required effects must match the descriptor");
        assert_eq!(wrong_effects, InvocationBindingError::Effects);

        let wrong_vault = request_context(
            RequestVault::new(),
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]),
        );
        assert!(matches!(
            registry.seal_present_invocation(&selection, &availability, &wrong_vault),
            Err(InvocationGrantError::SelectionAssetMismatch)
        ));

        let underprivileged = request_context(
            context.vault.clone(),
            registry.generation().clone(),
            availability.generation(),
            EffectSet::from_effects([Effect::Network]),
        );
        assert!(matches!(
            registry.seal_present_invocation(&selection, &availability, &underprivileged),
            Err(InvocationGrantError::EffectDenied)
        ));
    }

    #[test]
    fn builtin_materializer_is_bound_to_the_exact_entrypoint() {
        let registry = RegistrySnapshot::build(builtin_preserve_source_input())
            .expect("valid builtin registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-builtin".into(),
            None,
            GUAR.into(),
            vec![representation_with_facts(
                &vault,
                "audiovisual",
                &[StreamKind::Audio, StreamKind::Video],
                Some("video/mp4".into()),
                Vec::new(),
                SourceCapabilities {
                    duration: DurationState::Finite,
                    random_access: SupportState::Supported,
                    reconnect: SupportState::Supported,
                    direct_delivery: SupportState::Supported,
                    stable_lifetime: SourceStableLifetime::Until(now + Duration::hours(2)),
                },
            )],
        )
        .expect("valid asset");
        let context = request_context(
            vault,
            registry.generation().clone(),
            availability.generation(),
            EffectSet::none(),
        );
        let selection = registry
            .select_present("preserve", &asset, &availability, now)
            .expect("selection report")
            .selected
            .expect("selection");

        let error = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_direct_locator_materializer(selection.descriptor(), "other")
            .expect_err("builtin entrypoint is exact");
        assert_eq!(error, InvocationBindingError::Target);

        let error = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_materializer(
                selection.descriptor(),
                &SealedInvocationTarget::Builtin {
                    entrypoint: "direct".into(),
                },
                &EffectSet::none(),
            )
            .expect_err("zero-effect Direct cannot bind credential-bearing materialization");
        assert_eq!(error, InvocationBindingError::Effects);

        let materializer = registry
            .seal_present_invocation(&selection, &availability, &context)
            .expect("sealed invocation")
            .bind_direct_locator_materializer(selection.descriptor(), "direct")
            .expect("exact builtin entrypoint");
        assert_eq!(
            DirectLocatorMaterializer::sealed_requirements(&materializer),
            selection.requirements()
        );
        materializer
            .materialize_direct_locator(
                &asset,
                &asset.representations[0].locator,
                selection.requirements(),
                &context,
            )
            .expect("builtin lease plus grant materializes source");
    }

    #[test]
    fn single_and_split_assets_match_the_same_present_descriptor() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();

        for asset in [single_av_asset(now), split_asset(now)] {
            let report = registry
                .select_present("media-server", &asset, &availability, now)
                .expect("selection succeeds");
            assert!(report.selected.is_some());
            assert!(report.evaluations[0].rejection_reasons.is_empty());
        }
    }

    #[test]
    fn sealed_materializer_accepts_exact_selected_leases_for_single_and_split_assets() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let required_effects =
            EffectSet::from_effects([Effect::Network, Effect::Compute, Effect::Storage]);
        let expected_target = SealedInvocationTarget::Rpc {
            endpoint_origin: "https://presenter.example".into(),
        };

        for split in [false, true] {
            let vault = RequestVault::new();
            let representations = if split {
                vec![
                    representation(&vault, "video", &[StreamKind::Video], now),
                    representation(&vault, "audio", &[StreamKind::Audio], now),
                ]
            } else {
                vec![representation(
                    &vault,
                    "audiovisual",
                    &[StreamKind::Audio, StreamKind::Video],
                    now,
                )]
            };
            let asset = MediaAsset::new(
                if split {
                    "asset-selected-split"
                } else {
                    "asset-selected-single"
                }
                .into(),
                None,
                GUAR.into(),
                representations,
            )
            .expect("valid asset");
            let context = request_context(
                vault,
                registry.generation().clone(),
                availability.generation(),
                required_effects.clone(),
            );
            let selection = registry
                .select_present("media-server", &asset, &availability, now)
                .expect("selection report")
                .selected
                .expect("selection");
            let materializer = registry
                .seal_present_invocation(&selection, &availability, &context)
                .expect("sealed invocation")
                .bind_materializer(selection.descriptor(), &expected_target, &required_effects)
                .expect("bound materializer");

            for representation in &asset.representations {
                materializer
                    .materialize_source(
                        &asset,
                        &representation.locator,
                        selection.requirements(),
                        &EffectSet::from_effects([Effect::Network]),
                        &context,
                    )
                    .expect("every exact selected lease materializes");
            }
        }
    }

    #[test]
    fn selection_order_and_rejection_reasons_are_deterministic() {
        let registry = RegistrySnapshot::build(build_input(&[
            ("presenter.hls-short", ARTIFACT_A, 60),
            ("presenter.hls-long", ARTIFACT_B, 7_200),
        ]))
        .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let report = registry
            .select_present("media-server", &single_av_asset(now), &availability, now)
            .expect("selection succeeds");

        assert_eq!(
            report.selected.as_ref().map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.hls-long".into(),
                revision: "2.0.0+artifact".into(),
            })
        );
        assert_eq!(
            report.evaluations[0].rejection_reasons,
            vec![RejectionReason::LifetimeUnsatisfied]
        );
        assert!(report.evaluations[1].rejection_reasons.is_empty());
        assert_eq!(
            report.selected.as_ref().map(SealedSelection::reason),
            Some(SelectionReason::PresetOrder)
        );
    }

    #[test]
    fn caller_requirements_reuse_only_the_presets_allowlist_and_order() {
        let mut input = build_input(&[
            ("presenter.hls-short", ARTIFACT_A, 60),
            ("presenter.hls-long", ARTIFACT_B, 7_200),
            (
                "presenter.hls-outside-preset",
                "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                86_400,
            ),
        ]);
        input.presets[0].requirements.minimum_lifetime_seconds = 30;
        input.presets[0].ordered_implementations =
            vec!["presenter.hls-short".into(), "presenter.hls-long".into()];
        let registry = RegistrySnapshot::build(input).expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let asset = single_av_asset(now);

        let preset_report = registry
            .select_present("media-server", &asset, &availability, now)
            .expect("preset selection succeeds");
        assert_eq!(
            preset_report
                .selected
                .as_ref()
                .map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.hls-short".into(),
                revision: "2.0.0+artifact".into(),
            })
        );

        let caller_requirements = requirements();
        let caller_report = registry
            .select_present_with_requirements(
                "media-server",
                &caller_requirements,
                &asset,
                &availability,
                now,
            )
            .expect("caller-requirements selection succeeds");
        assert_eq!(
            caller_report
                .selected
                .as_ref()
                .map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.hls-long".into(),
                revision: "2.0.0+artifact".into(),
            })
        );
        assert_eq!(
            caller_report
                .selected
                .as_ref()
                .map(SealedSelection::requirements),
            Some(&caller_requirements)
        );
        assert_eq!(caller_report.evaluations.len(), 2);
        assert_eq!(
            caller_report.evaluations[0].rejection_reasons,
            vec![RejectionReason::LifetimeUnsatisfied]
        );
        assert!(caller_report.evaluations[1].rejection_reasons.is_empty());
        assert!(caller_report.evaluations.iter().all(|evaluation| {
            evaluation.descriptor.implementation_id != "presenter.hls-outside-preset"
        }));
    }

    #[test]
    fn caller_requirements_must_be_validated_before_selection() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let availability = registry.availability_state().snapshot();
        let now = Utc::now();
        let mut invalid_requirements = requirements();
        invalid_requirements.minimum_lifetime_seconds = MAX_MINIMUM_LIFETIME_SECONDS + 1;

        assert_eq!(
            registry.select_present_with_requirements(
                "media-server",
                &invalid_requirements,
                &single_av_asset(now),
                &availability,
                now,
            ),
            Err(SelectionError::InvalidRequirements)
        );
    }

    #[test]
    fn availability_filters_candidates_without_weakening_requirements() {
        let registry = RegistrySnapshot::build(build_input(&[
            ("presenter.hls-a", ARTIFACT_A, 7_200),
            ("presenter.hls-b", ARTIFACT_B, 7_200),
        ]))
        .expect("valid registry");
        let state = registry.availability_state();
        let first = DescriptorKey {
            implementation_id: "presenter.hls-a".into(),
            revision: "2.0.0+artifact".into(),
        };
        let before = state.snapshot().generation();
        let after = state.mark_unavailable(&first).expect("known descriptor");
        assert!(after > before);
        let now = Utc::now();
        let report = registry
            .select_present(
                "media-server",
                &single_av_asset(now),
                &state.snapshot(),
                now,
            )
            .expect("selection succeeds");

        assert_eq!(
            report.evaluations[0].rejection_reasons,
            vec![RejectionReason::Unavailable]
        );
        assert_eq!(
            report.selected.as_ref().map(SealedSelection::descriptor),
            Some(&DescriptorKey {
                implementation_id: "presenter.hls-b".into(),
                revision: "2.0.0+artifact".into(),
            })
        );
        assert_eq!(
            report.selected.as_ref().map(SealedSelection::requirements),
            Some(&requirements())
        );
    }

    #[test]
    fn quarantine_is_revision_scoped_and_advances_availability_generation() {
        let registry =
            RegistrySnapshot::build(build_input(&[("presenter.hls-a", ARTIFACT_A, 7_200)]))
                .expect("valid registry");
        let state = registry.availability_state();
        let key = DescriptorKey {
            implementation_id: "presenter.hls-a".into(),
            revision: "2.0.0+artifact".into(),
        };
        let before = state.snapshot().generation();
        let after = state.quarantine(&key).expect("known descriptor");
        assert!(after > before);
        assert_eq!(
            state.mark_available(&key),
            Err(AvailabilityError::RevisionQuarantined)
        );

        let now = Utc::now();
        let report = registry
            .select_present(
                "media-server",
                &single_av_asset(now),
                &state.snapshot(),
                now,
            )
            .expect("selection report");
        assert!(report.selected.is_none());
        assert_eq!(
            report.evaluations[0].rejection_reasons,
            vec![RejectionReason::Quarantined]
        );
    }
}
