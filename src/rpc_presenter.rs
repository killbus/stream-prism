use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER,
};
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::domain::{
    DurationState, Effect, EffectSet, MediaAsset, PresentationGuarantees,
    PresentationLeaseMaterial, PresentationRef, PresentationRequirements,
    PresentationStableLifetime, RegistryGeneration, RequestContext, RequirementLevel,
    SourceCapabilities, SourceLeaseMaterial, SourceStableLifetime, StreamKind, SupportState,
    MAX_REPRESENTATIONS, MAX_URL_BYTES,
};
use crate::ports::{
    LeaseMaterializer, PortError, PortErrorKind, Present, RetryAfterDeltaSeconds,
    TransportAttemptObservation,
};
use crate::registry::{
    DescriptorKey, HostingBinding, ImplementationDescriptor, PresentGuaranteeBasis,
    ProducedGuarantees, RegistrySnapshot, SealedInvocationTarget, SealedPresentInvocation,
    StableLifetimeClaim,
};

pub const PRESENT_RPC_PROTOCOL: &str = "present-rpc/2";
pub const PRESENT_PORT: &str = "media.present/1";
pub const PRESENT_RPC_SCHEMA_FINGERPRINT: &str =
    "sha256:4cd4aec93627442b5fabe3c255ce2e1f7cd9e4c48e9c28627b2e222da8e1e7e7";
pub const MAX_RPC_REQUEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_RPC_RESPONSE_BYTES: usize = 256 * 1024;

const MAX_HEADERS: usize = 32;
const MAX_HEADER_NAME_BYTES: usize = 128;
const MAX_HEADER_VALUE_BYTES: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RpcPresenterConfigError {
    InvalidEndpointOrigin,
    InvalidPlaybackOrigin,
    InvalidIdentity,
    InvalidEffects,
    InvalidResponseBound,
    InvalidSecretReference,
    SecretResolutionFailed,
    InvocationBindingMismatch,
}

impl fmt::Display for RpcPresenterConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidEndpointOrigin => "invalid Present RPC endpoint origin",
            Self::InvalidPlaybackOrigin => "invalid Present RPC playback origin",
            Self::InvalidIdentity => "invalid trusted Present RPC identity",
            Self::InvalidEffects => "invalid Present RPC effect contract",
            Self::InvalidResponseBound => "invalid Present RPC response bound",
            Self::InvalidSecretReference => "invalid Present RPC secret reference",
            Self::SecretResolutionFailed => "Present RPC secret resolution failed",
            Self::InvocationBindingMismatch => "Present RPC invocation binding mismatch",
        })
    }
}

impl std::error::Error for RpcPresenterConfigError {}

#[derive(Clone)]
pub struct RpcAuthorization(HeaderValue);

impl RpcAuthorization {
    pub fn bearer(secret: &str) -> Result<Self, RpcPresenterConfigError> {
        if secret.is_empty() || secret.len() > MAX_HEADER_VALUE_BYTES - "Bearer ".len() {
            return Err(RpcPresenterConfigError::SecretResolutionFailed);
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| RpcPresenterConfigError::SecretResolutionFailed)?;
        value.set_sensitive(true);
        Ok(Self(value))
    }
}

impl fmt::Debug for RpcAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RpcAuthorization(<redacted>)")
    }
}

pub trait SecretResolver: Send + Sync {
    fn resolve(&self, secret_ref: &str) -> Result<RpcAuthorization, RpcPresenterConfigError>;
}

#[derive(Clone)]
struct RpcPresenterConfig {
    endpoint_origin: String,
    allowed_playback_origins: BTreeSet<String>,
    implementation_id: String,
    implementation_revision: String,
    artifact_digest: String,
    conformance_record_digest: String,
    required_effects: EffectSet,
    produced_guarantees: ProducedGuarantees,
    maximum_response_bytes: usize,
    secret_ref: Option<String>,
    registry_generation: RegistryGeneration,
}

impl fmt::Debug for RpcPresenterConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcPresenterConfig")
            .field("endpoint_origin", &"<redacted>")
            .field(
                "allowed_playback_origin_count",
                &self.allowed_playback_origins.len(),
            )
            .field("implementation_id", &self.implementation_id)
            .field("implementation_revision", &self.implementation_revision)
            .field("artifact_digest", &self.artifact_digest)
            .field("conformance_record_digest", &self.conformance_record_digest)
            .field("schema_fingerprint", &PRESENT_RPC_SCHEMA_FINGERPRINT)
            .field("required_effects", &self.required_effects)
            .field("produced_guarantees", &self.produced_guarantees)
            .field("maximum_response_bytes", &self.maximum_response_bytes)
            .field(
                "secret_ref",
                &self.secret_ref.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone)]
pub struct RpcPresenterClient {
    client: reqwest::Client,
    endpoint_origin: String,
    handshake_url: Url,
    execution_url: Url,
    allowed_playback_origins: BTreeSet<String>,
    implementation_id: String,
    implementation_revision: String,
    artifact_digest: String,
    conformance_record_digest: String,
    schema_fingerprint: String,
    required_effects: EffectSet,
    produced_guarantees: ProducedGuarantees,
    maximum_response_bytes: usize,
    authorization: Option<RpcAuthorization>,
    registry_generation: RegistryGeneration,
}

#[derive(Clone, Debug)]
pub struct VerifiedRpcHandshake {
    descriptor: DescriptorKey,
    registry_generation: RegistryGeneration,
}

impl VerifiedRpcHandshake {
    pub(crate) fn descriptor(&self) -> &DescriptorKey {
        &self.descriptor
    }

    pub(crate) fn registry_generation(&self) -> &RegistryGeneration {
        &self.registry_generation
    }
}

impl fmt::Debug for RpcPresenterClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcPresenterClient")
            .field("endpoint_origin", &"<redacted>")
            .field(
                "allowed_playback_origin_count",
                &self.allowed_playback_origins.len(),
            )
            .field("implementation_id", &self.implementation_id)
            .field("implementation_revision", &self.implementation_revision)
            .field("schema_fingerprint", &self.schema_fingerprint)
            .field("maximum_response_bytes", &self.maximum_response_bytes)
            .field("authorization", &self.authorization)
            .finish()
    }
}

impl RpcPresenterClient {
    pub fn from_registry(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        allowed_playback_origins: BTreeSet<String>,
        secrets: &dyn SecretResolver,
    ) -> Result<Self, RpcPresenterConfigError> {
        let implementation = registry
            .descriptor(descriptor)
            .ok_or(RpcPresenterConfigError::InvalidIdentity)?;
        let ImplementationDescriptor::Present(present) = implementation else {
            return Err(RpcPresenterConfigError::InvalidIdentity);
        };
        let PresentGuaranteeBasis::Conformance(produced_guarantees) = &present.guarantee_basis
        else {
            return Err(RpcPresenterConfigError::InvalidIdentity);
        };
        let record = registry
            .conformance_record(&present.common.conformance_record_digest)
            .ok_or(RpcPresenterConfigError::InvalidIdentity)?;
        let binding = registry
            .binding(descriptor)
            .ok_or(RpcPresenterConfigError::InvalidIdentity)?;
        let HostingBinding::Rpc {
            endpoint_origin,
            secret_ref,
        } = &binding.hosting
        else {
            return Err(RpcPresenterConfigError::InvalidIdentity);
        };
        if record.implementation_id != present.common.implementation_id
            || record.revision != present.common.revision
            || record.artifact_digest != present.common.artifact_digest
            || record.record_digest != present.common.conformance_record_digest
        {
            return Err(RpcPresenterConfigError::InvalidIdentity);
        }
        Self::new(
            RpcPresenterConfig {
                endpoint_origin: endpoint_origin.clone(),
                allowed_playback_origins,
                implementation_id: present.common.implementation_id.clone(),
                implementation_revision: present.common.revision.clone(),
                artifact_digest: present.common.artifact_digest.clone(),
                conformance_record_digest: record.record_digest.clone(),
                required_effects: present.common.required_effects.clone(),
                produced_guarantees: produced_guarantees.clone(),
                maximum_response_bytes: MAX_RPC_RESPONSE_BYTES,
                secret_ref: secret_ref.clone(),
                registry_generation: registry.generation().clone(),
            },
            secrets,
        )
    }

    fn new(
        config: RpcPresenterConfig,
        secrets: &dyn SecretResolver,
    ) -> Result<Self, RpcPresenterConfigError> {
        crate::domain::validate_trusted_identifier(&config.implementation_id)
            .map_err(|_| RpcPresenterConfigError::InvalidIdentity)?;
        crate::domain::validate_revision(&config.implementation_revision)
            .map_err(|_| RpcPresenterConfigError::InvalidIdentity)?;
        for digest in [&config.artifact_digest, &config.conformance_record_digest] {
            crate::domain::validate_sha256_digest(digest)
                .map_err(|_| RpcPresenterConfigError::InvalidIdentity)?;
        }
        if !config.required_effects.contains(Effect::Network) {
            return Err(RpcPresenterConfigError::InvalidEffects);
        }
        if config.produced_guarantees.media_types.is_empty()
            || config.produced_guarantees.media_types.len() > MAX_REPRESENTATIONS
            || config
                .produced_guarantees
                .media_types
                .iter()
                .any(
                    |media_type| match crate::domain::normalize_media_type(media_type) {
                        Ok(normalized) => normalized != *media_type,
                        Err(_) => true,
                    },
                )
        {
            return Err(RpcPresenterConfigError::InvalidIdentity);
        }
        if config.maximum_response_bytes == 0
            || config.maximum_response_bytes > MAX_RPC_RESPONSE_BYTES
        {
            return Err(RpcPresenterConfigError::InvalidResponseBound);
        }

        let endpoint_origin = normalize_origin(&config.endpoint_origin)
            .map_err(|_| RpcPresenterConfigError::InvalidEndpointOrigin)?;
        let handshake_url = Url::parse(&format!("{endpoint_origin}/v2/present/handshake"))
            .map_err(|_| RpcPresenterConfigError::InvalidEndpointOrigin)?;
        let execution_url = Url::parse(&format!("{endpoint_origin}/v2/present"))
            .map_err(|_| RpcPresenterConfigError::InvalidEndpointOrigin)?;
        let allowed_playback_origins = config
            .allowed_playback_origins
            .iter()
            .map(|origin| {
                normalize_origin(origin).map_err(|_| RpcPresenterConfigError::InvalidPlaybackOrigin)
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        if allowed_playback_origins.is_empty() {
            return Err(RpcPresenterConfigError::InvalidPlaybackOrigin);
        }

        let authorization = match config.secret_ref.as_deref() {
            Some(secret_ref) => {
                if secret_ref.is_empty()
                    || secret_ref.len() > 256
                    || secret_ref.chars().any(char::is_control)
                {
                    return Err(RpcPresenterConfigError::InvalidSecretReference);
                }
                if !config.required_effects.contains(Effect::Secret) {
                    return Err(RpcPresenterConfigError::InvalidEffects);
                }
                Some(
                    secrets
                        .resolve(secret_ref)
                        .map_err(|_| RpcPresenterConfigError::SecretResolutionFailed)?,
                )
            }
            None => None,
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| RpcPresenterConfigError::InvalidEndpointOrigin)?;

        Ok(Self {
            client,
            endpoint_origin,
            handshake_url,
            execution_url,
            allowed_playback_origins,
            implementation_id: config.implementation_id,
            implementation_revision: config.implementation_revision,
            artifact_digest: config.artifact_digest,
            conformance_record_digest: config.conformance_record_digest,
            schema_fingerprint: PRESENT_RPC_SCHEMA_FINGERPRINT.into(),
            required_effects: config.required_effects,
            produced_guarantees: config.produced_guarantees,
            maximum_response_bytes: config.maximum_response_bytes,
            authorization,
            registry_generation: config.registry_generation,
        })
    }

    pub async fn validate_handshake(
        &self,
        context: &RequestContext,
    ) -> Result<VerifiedRpcHandshake, PortError> {
        self.validate_invocation_context(context)?;
        let request = self.with_protocol_headers(self.client.get(self.handshake_url.clone()));
        let response = send_bounded(request, self.maximum_response_bytes, context).await?;
        if response.status != StatusCode::OK {
            return Err(decode_rpc_error(
                response.status,
                &response.headers,
                &response.body,
            ));
        }
        require_json_content_type(&response.headers)?;
        let handshake: HandshakeResponse = serde_json::from_slice(&response.body)
            .map_err(|_| contract_error("Present RPC handshake response is invalid"))?;
        if handshake.protocol != PRESENT_RPC_PROTOCOL
            || handshake.port != PRESENT_PORT
            || handshake.schema_fingerprint != self.schema_fingerprint
            || handshake.implementation_id != self.implementation_id
            || handshake.implementation_revision != self.implementation_revision
            || handshake.artifact_digest != self.artifact_digest
            || handshake.conformance_record_digest != self.conformance_record_digest
        {
            return Err(contract_error(
                "Present RPC handshake identity does not match trusted local data",
            ));
        }
        Ok(VerifiedRpcHandshake {
            descriptor: DescriptorKey {
                implementation_id: self.implementation_id.clone(),
                revision: self.implementation_revision.clone(),
            },
            registry_generation: self.registry_generation.clone(),
        })
    }

    #[allow(dead_code)]
    pub(crate) fn bind(
        &self,
        invocation: SealedPresentInvocation,
    ) -> Result<RpcPresenter, RpcPresenterConfigError> {
        let descriptor = DescriptorKey {
            implementation_id: self.implementation_id.clone(),
            revision: self.implementation_revision.clone(),
        };
        let target = SealedInvocationTarget::Rpc {
            endpoint_origin: self.endpoint_origin.clone(),
        };
        let materializer = invocation
            .bind_materializer(&descriptor, &target, &self.required_effects)
            .map_err(|_| RpcPresenterConfigError::InvocationBindingMismatch)?;
        Ok(RpcPresenter {
            binding: self.clone(),
            materializer: Arc::new(materializer),
            buffered_request: Arc::new(Mutex::new(None)),
        })
    }

    fn validate_invocation_context(&self, context: &RequestContext) -> Result<(), PortError> {
        if !context.has_time_remaining(Utc::now()) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        if context.registry_generation != self.registry_generation {
            return Err(PortError::new(PortErrorKind::Misconfigured)
                .with_safe_detail("Present RPC client belongs to another registry generation"));
        }
        if !context.effect_grants.is_superset(&self.required_effects) {
            return Err(PortError::new(PortErrorKind::EffectDenied));
        }
        Ok(())
    }

    fn with_protocol_headers(&self, mut request: RequestBuilder) -> RequestBuilder {
        request = request.header(ACCEPT, "application/json");
        if let Some(authorization) = &self.authorization {
            request = request.header(AUTHORIZATION, authorization.0.clone());
        }
        request
    }
}

#[derive(Clone)]
pub struct RpcPresenter {
    binding: RpcPresenterClient,
    materializer: Arc<dyn LeaseMaterializer>,
    buffered_request: Arc<Mutex<Option<BufferedLogicalRequest>>>,
}

impl fmt::Debug for RpcPresenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcPresenter")
            .field("binding", &self.binding)
            .field("materializer", &"<sealed>")
            .field("buffered_request", &"<redacted>")
            .finish()
    }
}

impl RpcPresenter {
    #[cfg(test)]
    fn with_materializer(
        binding: RpcPresenterClient,
        materializer: Arc<dyn LeaseMaterializer>,
    ) -> Self {
        Self {
            binding,
            materializer,
            buffered_request: Arc::new(Mutex::new(None)),
        }
    }

    fn build_wire_request(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<BufferedExecutionRequest, PortError> {
        self.binding.validate_invocation_context(context)?;
        if asset.auth_scope_digest != context.auth_scope_digest {
            return Err(PortError::new(PortErrorKind::EffectDenied));
        }
        crate::domain::validate_opaque_identifier(&context.correlation_token)
            .map_err(|_| contract_error("request correlation identity is invalid"))?;

        let source_effects = EffectSet::from_effects([Effect::Network]);
        let mut representations = Vec::with_capacity(asset.representations.len());
        for representation in &asset.representations {
            let material = self.materializer.materialize_source(
                asset,
                &representation.locator,
                requirements,
                &source_effects,
                context,
            )?;
            representations.push(wire_representation(
                representation,
                material,
                &self.binding.endpoint_origin,
            )?);
        }

        let request = ExecutionRequest {
            protocol: PRESENT_RPC_PROTOCOL,
            schema_fingerprint: &self.binding.schema_fingerprint,
            implementation_id: &self.binding.implementation_id,
            implementation_revision: &self.binding.implementation_revision,
            request_id: &context.correlation_token,
            deadline_unix_ms: context.deadline.timestamp_millis(),
            asset: WireAsset {
                resolution_id: &asset.asset_id,
                revision: asset.revision.as_deref(),
                auth_scope_digest: &asset.auth_scope_digest,
                representations,
            },
            requirements: WireRequirements::from(requirements),
        };
        let bytes = canonical_json_bytes(&request)?;
        if bytes.len() > MAX_RPC_REQUEST_BYTES {
            return Err(contract_error("Present RPC request exceeds the size bound"));
        }
        let body_digest = sha256_digest(&bytes);
        let idempotency_key = idempotency_key(
            context,
            &self.binding.schema_fingerprint,
            &self.binding.implementation_id,
            &self.binding.implementation_revision,
            asset,
            requirements,
            &body_digest,
        )?;
        Ok(BufferedExecutionRequest {
            bytes,
            idempotency_key,
        })
    }

    fn buffer_for_attempt(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<BufferedExecutionRequest, PortError> {
        self.binding.validate_invocation_context(context)?;
        if asset.auth_scope_digest != context.auth_scope_digest
            || asset
                .representations
                .iter()
                .any(|representation| !context.vault.owns_source(&representation.locator))
        {
            return Err(PortError::new(PortErrorKind::EffectDenied));
        }
        crate::domain::validate_opaque_identifier(&context.correlation_token)
            .map_err(|_| contract_error("request correlation identity is invalid"))?;
        if asset.representations.iter().any(|representation| {
            matches!(
                representation.capabilities.stable_lifetime,
                SourceStableLifetime::Until(until) if until <= Utc::now()
            )
        }) {
            return Err(PortError::new(PortErrorKind::Expired));
        }

        let identity = LogicalRequestIdentity {
            asset: asset.clone(),
            requirements: requirements.clone(),
            correlation_token: context.correlation_token.clone(),
            idempotency_seed: *context.idempotency_seed.as_bytes(),
            deadline: context.deadline,
            auth_scope_digest: context.auth_scope_digest.clone(),
            effect_grants: context.effect_grants.clone(),
            registry_generation: context.registry_generation.as_str().to_owned(),
            availability_generation: context.availability_generation.value(),
        };
        let mut buffered = self
            .buffered_request
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = buffered.as_ref() {
            if existing.identity != identity {
                return Err(contract_error("Present RPC retry request identity changed"));
            }
            return Ok(existing.request.clone());
        }

        let candidate = self.build_wire_request(asset, requirements, context)?;
        *buffered = Some(BufferedLogicalRequest {
            identity,
            request: candidate.clone(),
        });
        Ok(candidate)
    }

    async fn execute_once(
        &self,
        request: &BufferedExecutionRequest,
        context: &RequestContext,
    ) -> Result<BoundedResponse, PortError> {
        let builder = self
            .binding
            .with_protocol_headers(self.binding.client.post(self.binding.execution_url.clone()))
            .header(CONTENT_TYPE, "application/json")
            .header("Idempotency-Key", &request.idempotency_key)
            .body(request.bytes.clone());
        send_bounded(builder, self.binding.maximum_response_bytes, context).await
    }

    fn decode_success(
        &self,
        response: BoundedResponse,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<PresentationRef, PortError> {
        if response.status != StatusCode::OK {
            return Err(decode_rpc_error(
                response.status,
                &response.headers,
                &response.body,
            ));
        }
        require_json_content_type(&response.headers)?;
        let wire: ExecutionSuccess = serde_json::from_slice(&response.body)
            .map_err(|_| contract_error("Present RPC success response is invalid"))?;
        if wire.protocol != PRESENT_RPC_PROTOCOL {
            return Err(contract_error("Present RPC success protocol is invalid"));
        }

        let url = validate_http_url(&wire.presentation.url)?;
        let origin = url.origin().ascii_serialization();
        if !self.binding.allowed_playback_origins.contains(&origin) {
            return Err(contract_error("Present RPC playback origin is not allowed"));
        }
        let media_type = crate::domain::normalize_media_type(&wire.presentation.media_type)
            .map_err(|_| contract_error("Present RPC media type is invalid"))?;
        let expires_at = parse_nullable_timestamp(&wire.presentation.expires_at)?;
        let stable_lifetime =
            parse_presentation_lifetime(wire.presentation.guarantees.stable_lifetime, expires_at)?;
        let guarantees = PresentationGuarantees {
            finite: wire.presentation.guarantees.finite,
            random_access: wire.presentation.guarantees.random_access,
            reconnect: wire.presentation.guarantees.reconnect,
            stable_lifetime,
        };
        let now = Utc::now();
        if expires_at.is_some_and(|expiry| expiry <= now) {
            return Err(PortError::new(PortErrorKind::Expired));
        }
        validate_produced_guarantees(
            &media_type,
            &guarantees,
            &self.binding.produced_guarantees,
            now,
        )?;
        if !guarantees
            .requirement_failures(requirements, &media_type, now)
            .is_empty()
        {
            return Err(contract_error(
                "Present RPC result does not satisfy sealed requirements",
            ));
        }

        let locator = context.vault.issue_presentation(PresentationLeaseMaterial {
            url,
            headers: Vec::new(),
            expires_at,
        });
        PresentationRef::new(locator, media_type, guarantees, expires_at)
            .map_err(|_| contract_error("Present RPC result violates the domain contract"))
    }
}

#[async_trait]
impl Present for RpcPresenter {
    fn required_effects(&self) -> EffectSet {
        self.binding.required_effects.clone()
    }

    async fn present(
        &self,
        asset: &MediaAsset,
        requirements: &PresentationRequirements,
        context: &RequestContext,
    ) -> Result<PresentationRef, PortError> {
        let request = self.buffer_for_attempt(asset, requirements, context)?;
        let response = self.execute_once(&request, context).await?;
        self.decode_success(response, requirements, context)
    }
}

#[derive(Clone, Eq, PartialEq)]
struct BufferedExecutionRequest {
    bytes: Vec<u8>,
    idempotency_key: String,
}

#[derive(Clone, Eq, PartialEq)]
struct BufferedLogicalRequest {
    identity: LogicalRequestIdentity,
    request: BufferedExecutionRequest,
}

#[derive(Clone, Eq, PartialEq)]
struct LogicalRequestIdentity {
    asset: MediaAsset,
    requirements: PresentationRequirements,
    correlation_token: String,
    idempotency_seed: [u8; 32],
    deadline: DateTime<Utc>,
    auth_scope_digest: String,
    effect_grants: EffectSet,
    registry_generation: String,
    availability_generation: u64,
}

struct BoundedResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Serialize)]
struct ExecutionRequest<'a> {
    protocol: &'static str,
    schema_fingerprint: &'a str,
    implementation_id: &'a str,
    implementation_revision: &'a str,
    request_id: &'a str,
    deadline_unix_ms: i64,
    asset: WireAsset<'a>,
    requirements: WireRequirements<'a>,
}

#[derive(Serialize)]
struct WireAsset<'a> {
    resolution_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<&'a str>,
    auth_scope_digest: &'a str,
    representations: Vec<WireRepresentation<'a>>,
}

#[derive(Serialize)]
struct WireRepresentation<'a> {
    id: &'a str,
    source: WireSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'a str>,
    streams: Vec<WireStream<'a>>,
    capabilities: WireSourceCapabilities,
    evidence_digest: &'a str,
}

#[derive(Serialize)]
struct WireSource {
    url: String,
    headers: BTreeMap<String, String>,
    source_origin: String,
    allowed_recipient: String,
}

#[derive(Serialize)]
struct WireStream<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    codec: Option<&'a str>,
}

#[derive(Serialize)]
struct WireSourceCapabilities {
    duration: &'static str,
    random_access: &'static str,
    reconnect: &'static str,
    direct_delivery: &'static str,
    stable_lifetime: WireSourceLifetime,
}

#[derive(Serialize)]
#[serde(untagged)]
enum WireSourceLifetime {
    State(&'static str),
    Until { until: String },
}

#[derive(Serialize)]
struct WireRequirements<'a> {
    accepted_media_types: &'a [String],
    finite: &'static str,
    random_access: &'static str,
    reconnect: &'static str,
    minimum_lifetime_seconds: u64,
}

impl<'a> From<&'a PresentationRequirements> for WireRequirements<'a> {
    fn from(requirements: &'a PresentationRequirements) -> Self {
        Self {
            accepted_media_types: &requirements.accepted_media_types,
            finite: requirement_name(requirements.finite),
            random_access: requirement_name(requirements.random_access),
            reconnect: requirement_name(requirements.reconnect),
            minimum_lifetime_seconds: requirements.minimum_lifetime_seconds,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandshakeResponse {
    protocol: String,
    port: String,
    schema_fingerprint: String,
    implementation_id: String,
    implementation_revision: String,
    artifact_digest: String,
    conformance_record_digest: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecutionSuccess {
    protocol: String,
    presentation: WirePresentation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePresentation {
    url: String,
    media_type: String,
    expires_at: serde_json::Value,
    guarantees: WireGuarantees,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireGuarantees {
    finite: bool,
    random_access: bool,
    reconnect: bool,
    stable_lifetime: WirePresentationLifetime,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WirePresentationLifetime {
    State(String),
    Until { until: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecutionError {
    protocol: String,
    code: String,
}

fn wire_representation<'a>(
    representation: &'a crate::domain::SourceRepresentation,
    material: SourceLeaseMaterial,
    allowed_recipient: &str,
) -> Result<WireRepresentation<'a>, PortError> {
    validate_http_url(material.url.as_str())?;
    let source_origin = material.url.origin().ascii_serialization();
    if source_origin == "null" || source_origin != material.source_origin {
        return Err(contract_error("materialized source origin is invalid"));
    }
    let lease_lifetime_matches = match (
        &representation.capabilities.stable_lifetime,
        material.expires_at,
    ) {
        (SourceStableLifetime::Until(until), Some(expires_at)) => *until == expires_at,
        (SourceStableLifetime::Unknown | SourceStableLifetime::Unbounded, None) => true,
        _ => false,
    };
    if !lease_lifetime_matches {
        return Err(contract_error(
            "materialized source lifetime is inconsistent",
        ));
    }
    let headers = normalized_headers(material.headers)?;
    Ok(WireRepresentation {
        id: &representation.id,
        source: WireSource {
            url: material.url.to_string(),
            headers,
            source_origin,
            allowed_recipient: allowed_recipient.to_owned(),
        },
        media_type: representation.media_type.as_deref(),
        streams: representation
            .streams
            .iter()
            .map(|stream| WireStream {
                kind: stream_name(stream.kind),
                codec: stream.codec.as_deref(),
            })
            .collect(),
        capabilities: WireSourceCapabilities::from(&representation.capabilities),
        evidence_digest: &representation.evidence.digest,
    })
}

impl From<&SourceCapabilities> for WireSourceCapabilities {
    fn from(capabilities: &SourceCapabilities) -> Self {
        Self {
            duration: duration_name(capabilities.duration),
            random_access: support_name(capabilities.random_access),
            reconnect: support_name(capabilities.reconnect),
            direct_delivery: support_name(capabilities.direct_delivery),
            stable_lifetime: match capabilities.stable_lifetime {
                SourceStableLifetime::Unknown => WireSourceLifetime::State("unknown"),
                SourceStableLifetime::Unbounded => WireSourceLifetime::State("unbounded"),
                SourceStableLifetime::Until(until) => WireSourceLifetime::Until {
                    until: timestamp(until),
                },
            },
        }
    }
}

async fn send_bounded(
    request: RequestBuilder,
    maximum_response_bytes: usize,
    context: &RequestContext,
) -> Result<BoundedResponse, PortError> {
    let now = Utc::now();
    if !context.has_time_remaining(now) {
        return Err(PortError::new(PortErrorKind::DeadlineExceeded));
    }
    let remaining = (context.deadline - now)
        .to_std()
        .unwrap_or_else(|_| Duration::from_millis(1));
    let send = request.timeout(remaining).send();
    tokio::pin!(send);
    let mut response = tokio::select! {
        biased;
        _ = context.cancellation.cancelled() => {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        result = &mut send => result.map_err(|error| transport_error(error, context))?,
    };
    let status = response.status();
    let headers = response.headers().clone();
    validate_response_headers(&headers)?;

    let mut body = Vec::new();
    loop {
        let next_chunk = response.chunk();
        tokio::pin!(next_chunk);
        let chunk = tokio::select! {
            biased;
            _ = context.cancellation.cancelled() => {
                return Err(PortError::new(PortErrorKind::DeadlineExceeded));
            }
            result = &mut next_chunk => result.map_err(|error| transport_error(error, context))?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if body.len().saturating_add(chunk.len()) > maximum_response_bytes {
            return Err(contract_error(
                "Present RPC response exceeds the size bound",
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(BoundedResponse {
        status,
        headers,
        body,
    })
}

fn decode_rpc_error(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> PortError {
    if require_json_content_type(headers).is_err() {
        return contract_error("Present RPC error content type is invalid");
    }
    let parsed = serde_json::from_slice::<ExecutionError>(body).ok();
    let Some(error) = parsed.filter(|error| error.protocol == PRESENT_RPC_PROTOCOL) else {
        return contract_error("Present RPC error response is invalid");
    };
    let (kind, retryable) = match (status.as_u16(), error.code.as_str()) {
        (400, "invalid_request") | (409, "idempotency_conflict") => {
            (PortErrorKind::ContractViolation, false)
        }
        (401, "unauthorized") | (403, "forbidden") => (PortErrorKind::UnauthorizedUpstream, false),
        (422, "requirements_unsatisfied") => (PortErrorKind::RequirementsUnsatisfied, false),
        (429, "overloaded") => (PortErrorKind::Unavailable, true),
        (500, "internal_error") => (PortErrorKind::UpstreamFailure, false),
        (502, "upstream_failure") => (PortErrorKind::UpstreamFailure, true),
        (503, "unavailable") => (PortErrorKind::Unavailable, true),
        (504, "deadline_exceeded") => (PortErrorKind::DeadlineExceeded, true),
        _ => return contract_error("Present RPC error status and code do not match"),
    };
    let error = PortError::new(kind);
    if retryable {
        let retry_after = headers
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .and_then(RetryAfterDeltaSeconds::new);
        error.with_attempt_observation(TransportAttemptObservation::HttpStatus {
            status: status.as_u16(),
            retry_after,
        })
    } else {
        error
    }
}

fn validate_produced_guarantees(
    media_type: &str,
    actual: &PresentationGuarantees,
    expected: &ProducedGuarantees,
    now: DateTime<Utc>,
) -> Result<(), PortError> {
    if !expected.media_types.contains(media_type)
        || actual.finite != expected.finite
        || actual.random_access != expected.random_access
        || actual.reconnect != expected.reconnect
    {
        return Err(contract_error(
            "Present RPC result does not match trusted guarantees",
        ));
    }
    let lifetime_matches = match (&expected.stable_lifetime, &actual.stable_lifetime) {
        (StableLifetimeClaim::Unbounded, PresentationStableLifetime::Unbounded) => true,
        (
            StableLifetimeClaim::AtLeastSeconds(minimum),
            PresentationStableLifetime::Until(until),
        ) => (*until - now).num_seconds().max(0) as u64 >= *minimum,
        _ => false,
    };
    if !lifetime_matches {
        return Err(contract_error(
            "Present RPC lifetime does not match trusted guarantees",
        ));
    }
    Ok(())
}

fn parse_nullable_timestamp(value: &serde_json::Value) -> Result<Option<DateTime<Utc>>, PortError> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(value) if value.len() <= 35 => parse_timestamp(value).map(Some),
        _ => Err(contract_error("Present RPC expiry is invalid")),
    }
}

fn parse_presentation_lifetime(
    value: WirePresentationLifetime,
    expires_at: Option<DateTime<Utc>>,
) -> Result<PresentationStableLifetime, PortError> {
    match (value, expires_at) {
        (WirePresentationLifetime::State(value), None) if value == "unbounded" => {
            Ok(PresentationStableLifetime::Unbounded)
        }
        (WirePresentationLifetime::Until { until }, Some(expires_at)) => {
            let until = parse_timestamp(&until)?;
            if until != expires_at {
                return Err(contract_error(
                    "Present RPC expiry and lifetime do not agree",
                ));
            }
            Ok(PresentationStableLifetime::Until(until))
        }
        _ => Err(contract_error(
            "Present RPC expiry and lifetime shape do not agree",
        )),
    }
}

fn parse_timestamp(value: &str) -> Result<DateTime<Utc>, PortError> {
    if value.len() > 35 {
        return Err(contract_error("Present RPC timestamp exceeds its bound"));
    }
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| contract_error("Present RPC timestamp is invalid"))
}

fn validate_http_url(value: &str) -> Result<Url, PortError> {
    if value.len() > MAX_URL_BYTES || !has_valid_percent_encoding(value) {
        return Err(contract_error("Present RPC locator is invalid"));
    }
    let url = Url::parse(value).map_err(|_| contract_error("Present RPC locator is invalid"))?;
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
        || url.fragment().is_some()
    {
        return Err(contract_error("Present RPC locator is unsafe"));
    }
    Ok(url)
}

fn normalize_origin(value: &str) -> Result<String, ()> {
    if value.len() > 512 {
        return Err(());
    }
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

fn normalized_headers(
    headers: Vec<(String, String)>,
) -> Result<BTreeMap<String, String>, PortError> {
    if headers.len() > MAX_HEADERS {
        return Err(contract_error(
            "materialized headers exceed the count bound",
        ));
    }
    let mut total = 0usize;
    let mut normalized = BTreeMap::new();
    for (name, value) in headers {
        if name.len() > MAX_HEADER_NAME_BYTES || value.len() > MAX_HEADER_VALUE_BYTES {
            return Err(contract_error(
                "materialized header exceeds its field bound",
            ));
        }
        total = total
            .checked_add(name.len())
            .and_then(|total| total.checked_add(value.len()))
            .ok_or_else(|| contract_error("materialized headers exceed the byte bound"))?;
        let normalized_name = name.to_ascii_lowercase();
        if HeaderName::from_bytes(normalized_name.as_bytes()).is_err()
            || matches!(
                normalized_name.as_str(),
                "host"
                    | "connection"
                    | "content-length"
                    | "transfer-encoding"
                    | "proxy-authorization"
                    | "proxy-connection"
                    | "te"
                    | "trailer"
                    | "upgrade"
            )
            || HeaderValue::from_str(&value).is_err()
            || normalized.insert(normalized_name, value).is_some()
        {
            return Err(contract_error("materialized header is invalid"));
        }
    }
    if total > MAX_HEADER_BYTES {
        return Err(contract_error("materialized headers exceed the byte bound"));
    }
    Ok(normalized)
}

fn validate_response_headers(headers: &HeaderMap) -> Result<(), PortError> {
    if headers.len() > MAX_HEADERS {
        return Err(contract_error("Present RPC headers exceed the count bound"));
    }
    let total = headers.iter().try_fold(0usize, |total, (name, value)| {
        if name.as_str().len() > MAX_HEADER_NAME_BYTES
            || value.as_bytes().len() > MAX_HEADER_VALUE_BYTES
        {
            return None;
        }
        total
            .checked_add(name.as_str().len())?
            .checked_add(value.as_bytes().len())
    });
    if total.is_none_or(|total| total > MAX_HEADER_BYTES) {
        return Err(contract_error("Present RPC headers exceed the byte bound"));
    }
    Ok(())
}

fn require_json_content_type(headers: &HeaderMap) -> Result<(), PortError> {
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(contract_error("Present RPC content type is invalid"));
    }
    Ok(())
}

fn canonical_json_bytes(value: &impl Serialize) -> Result<Vec<u8>, PortError> {
    // The frozen RPC DTO contains only integers, booleans, strings, arrays and
    // ASCII-keyed objects. serde_json's sorted map representation therefore
    // produces the RFC 8785 form without the floating-point edge cases JCS adds.
    let value = serde_json::to_value(value)
        .map_err(|_| contract_error("Present RPC request cannot be canonicalized"))?;
    serde_json::to_vec(&value)
        .map_err(|_| contract_error("Present RPC request cannot be canonicalized"))
}

fn idempotency_key(
    context: &RequestContext,
    schema_fingerprint: &str,
    implementation_id: &str,
    implementation_revision: &str,
    asset: &MediaAsset,
    requirements: &PresentationRequirements,
    body_digest: &str,
) -> Result<String, PortError> {
    let requirements_bytes = canonical_json_bytes(&WireRequirements::from(requirements))?;
    let requirements_digest = sha256_digest(&requirements_bytes);
    let resolution_digest = asset_resolution_digest(asset);
    let mut digest = Sha256::new();
    for value in [
        context.idempotency_seed.as_bytes().as_slice(),
        context.registry_generation.as_str().as_bytes(),
        schema_fingerprint.as_bytes(),
        implementation_id.as_bytes(),
        implementation_revision.as_bytes(),
        resolution_digest.as_bytes(),
        asset.auth_scope_digest.as_bytes(),
        requirements_digest.as_bytes(),
        body_digest.as_bytes(),
    ] {
        update_length_prefixed(&mut digest, value);
    }
    Ok(format!("sha256:{:x}", digest.finalize()))
}

fn asset_resolution_digest(asset: &MediaAsset) -> String {
    let mut digest = Sha256::new();
    update_length_prefixed(&mut digest, asset.asset_id.as_bytes());
    update_length_prefixed(
        &mut digest,
        asset.revision.as_deref().unwrap_or_default().as_bytes(),
    );
    for representation in &asset.representations {
        update_length_prefixed(&mut digest, representation.id.as_bytes());
        update_length_prefixed(&mut digest, representation.evidence.digest.as_bytes());
    }
    format!("sha256:{:x}", digest.finalize())
}

fn update_length_prefixed(digest: &mut Sha256, value: &[u8]) {
    digest.update((value.len() as u64).to_be_bytes());
    digest.update(value);
}

fn sha256_digest(value: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(value))
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn requirement_name(value: RequirementLevel) -> &'static str {
    match value {
        RequirementLevel::Any => "any",
        RequirementLevel::Required => "required",
    }
}

fn duration_name(value: DurationState) -> &'static str {
    match value {
        DurationState::Unknown => "unknown",
        DurationState::Finite => "finite",
        DurationState::Open => "open",
    }
}

fn support_name(value: SupportState) -> &'static str {
    match value {
        SupportState::Unknown => "unknown",
        SupportState::Supported => "supported",
        SupportState::Unsupported => "unsupported",
    }
}

fn stream_name(value: StreamKind) -> &'static str {
    match value {
        StreamKind::Audio => "audio",
        StreamKind::Video => "video",
    }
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

fn transport_error(error: reqwest::Error, context: &RequestContext) -> PortError {
    if error.is_timeout() || !context.has_time_remaining(Utc::now()) {
        PortError::new(PortErrorKind::DeadlineExceeded)
    } else {
        PortError::new(PortErrorKind::UpstreamFailure)
            .with_private_diagnostic("Present RPC transport disconnected")
            .with_attempt_observation(TransportAttemptObservation::Disconnect)
    }
}

fn contract_error(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::ContractViolation)
        .with_safe_detail("Present RPC contract was violated")
        .with_private_diagnostic(private_diagnostic)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use axum::body::{Body, Bytes};
    use axum::extract::State;
    use axum::http::{HeaderMap as AxumHeaderMap, StatusCode as AxumStatusCode};
    use axum::response::Response;
    use axum::routing::{get, post};
    use axum::Router;
    use chrono::Duration as ChronoDuration;
    use serde_json::{json, Value};

    use crate::domain::{
        AvailabilityGeneration, CancellationToken, CapabilityEvidence, EvidenceMethod,
        IdempotencySeed, MediaStream, RegistryGeneration, RequestVault, SourceRepresentation,
    };

    use super::*;

    const SCHEMA: &str = PRESENT_RPC_SCHEMA_FINGERPRINT;
    const ARTIFACT: &str =
        "sha256:2222222222222222222222222222222222222222222222222222222222222222";
    const RECORD: &str = "sha256:3333333333333333333333333333333333333333333333333333333333333333";
    const AUTH_SCOPE: &str =
        "sha256:4444444444444444444444444444444444444444444444444444444444444444";
    const EVIDENCE: &str =
        "sha256:5555555555555555555555555555555555555555555555555555555555555555";

    struct TestSecrets;

    impl SecretResolver for TestSecrets {
        fn resolve(&self, secret_ref: &str) -> Result<RpcAuthorization, RpcPresenterConfigError> {
            if secret_ref == "env://PRESENTER_TOKEN" {
                RpcAuthorization::bearer("rpc-secret-sentinel")
            } else {
                Err(RpcPresenterConfigError::SecretResolutionFailed)
            }
        }
    }

    struct TestMaterializer {
        materials: Vec<SourceLeaseMaterial>,
        calls: AtomicUsize,
        requested_effects: Mutex<Vec<EffectSet>>,
    }

    impl LeaseMaterializer for TestMaterializer {
        fn materialize_source(
            &self,
            _asset: &MediaAsset,
            _lease: &crate::domain::SourceLease,
            _requirements: &PresentationRequirements,
            requested_effects: &EffectSet,
            _context: &RequestContext,
        ) -> Result<SourceLeaseMaterial, PortError> {
            self.requested_effects
                .lock()
                .unwrap()
                .push(requested_effects.clone());
            let index = self.calls.fetch_add(1, Ordering::SeqCst) % self.materials.len();
            Ok(self.materials[index].clone())
        }
    }

    fn required_effects() -> EffectSet {
        EffectSet::from_effects([
            Effect::Network,
            Effect::Compute,
            Effect::Storage,
            Effect::Secret,
        ])
    }

    #[test]
    fn compiled_rpc_schema_fingerprint_matches_the_release_manifest() {
        let manifest: Value =
            serde_json::from_str(include_str!("../schemas/v2/contract-manifest.json"))
                .expect("valid contract manifest");
        assert_eq!(
            manifest["schema_fingerprint"],
            Value::String(PRESENT_RPC_SCHEMA_FINGERPRINT.into())
        );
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

    fn context() -> RequestContext {
        RequestContext {
            correlation_token: "request-local-01".into(),
            idempotency_seed: IdempotencySeed::from_bytes([7; 32]),
            deadline: Utc::now() + ChronoDuration::seconds(30),
            cancellation: CancellationToken::default(),
            auth_scope_digest: AUTH_SCOPE.into(),
            effect_grants: required_effects(),
            registry_generation: RegistryGeneration::from_digest(SCHEMA.into()),
            availability_generation: AvailabilityGeneration::initial(),
            vault: RequestVault::new(),
        }
    }

    fn config(endpoint_origin: impl Into<String>) -> RpcPresenterConfig {
        RpcPresenterConfig {
            endpoint_origin: endpoint_origin.into(),
            allowed_playback_origins: BTreeSet::from(["https://playback.example".into()]),
            implementation_id: "presenter.example.hls".into(),
            implementation_revision: "2.0.0+artifact1".into(),
            artifact_digest: ARTIFACT.into(),
            conformance_record_digest: RECORD.into(),
            required_effects: required_effects(),
            produced_guarantees: ProducedGuarantees {
                media_types: BTreeSet::from(["application/vnd.apple.mpegurl".into()]),
                finite: true,
                random_access: true,
                reconnect: true,
                stable_lifetime: StableLifetimeClaim::AtLeastSeconds(3_600),
            },
            maximum_response_bytes: MAX_RPC_RESPONSE_BYTES,
            secret_ref: Some("env://PRESENTER_TOKEN".into()),
            registry_generation: RegistryGeneration::from_digest(SCHEMA.into()),
        }
    }

    fn source_material(url: &str, expires_at: DateTime<Utc>) -> SourceLeaseMaterial {
        let url = Url::parse(url).expect("test source URL");
        SourceLeaseMaterial {
            source_origin: url.origin().ascii_serialization(),
            url,
            headers: vec![("user-agent".into(), "StreamPrism-Presenter/2".into())],
            expires_at: Some(expires_at),
            auth_scope_digest: AUTH_SCOPE.into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        }
    }

    fn representation(
        context: &RequestContext,
        id: &str,
        material: SourceLeaseMaterial,
        kind: StreamKind,
    ) -> SourceRepresentation {
        let issued = context.vault.issue_source(material.clone());
        SourceRepresentation {
            id: id.into(),
            locator: issued.locator,
            access: issued.access,
            media_type: Some(match kind {
                StreamKind::Audio => "audio/mp4".into(),
                StreamKind::Video => "video/mp4".into(),
            }),
            streams: vec![MediaStream {
                kind,
                codec: Some(match kind {
                    StreamKind::Audio => "mp4a.40.2".into(),
                    StreamKind::Video => "avc1.640028".into(),
                }),
            }],
            capabilities: SourceCapabilities {
                duration: DurationState::Finite,
                random_access: SupportState::Supported,
                reconnect: SupportState::Supported,
                direct_delivery: SupportState::Unsupported,
                stable_lifetime: SourceStableLifetime::Until(
                    material.expires_at.expect("bounded test source"),
                ),
            },
            evidence: CapabilityEvidence {
                issuer_implementation_id: "resolver.youtube".into(),
                issuer_revision: "1.0.0".into(),
                method: EvidenceMethod::WrapperContract,
                digest: EVIDENCE.into(),
            },
        }
    }

    fn split_asset(
        context: &RequestContext,
        expires_at: DateTime<Utc>,
    ) -> (MediaAsset, Vec<SourceLeaseMaterial>) {
        let video = source_material("https://source.example/video", expires_at);
        let audio = source_material("https://source.example/audio", expires_at);
        let asset = MediaAsset::new(
            "resolution-01".into(),
            Some(EVIDENCE.into()),
            AUTH_SCOPE.into(),
            vec![
                representation(context, "video", video.clone(), StreamKind::Video),
                representation(context, "audio", audio.clone(), StreamKind::Audio),
            ],
        )
        .expect("valid split asset");
        (asset, vec![video, audio])
    }

    fn presenter(
        endpoint_origin: impl Into<String>,
        materials: Vec<SourceLeaseMaterial>,
    ) -> RpcPresenter {
        let binding = RpcPresenterClient::new(config(endpoint_origin), &TestSecrets)
            .expect("valid RPC binding");
        RpcPresenter::with_materializer(
            binding,
            Arc::new(TestMaterializer {
                materials,
                calls: AtomicUsize::new(0),
                requested_effects: Mutex::new(Vec::new()),
            }),
        )
    }

    fn handshake() -> Value {
        json!({
            "protocol": PRESENT_RPC_PROTOCOL,
            "port": PRESENT_PORT,
            "schema_fingerprint": SCHEMA,
            "implementation_id": "presenter.example.hls",
            "implementation_revision": "2.0.0+artifact1",
            "artifact_digest": ARTIFACT,
            "conformance_record_digest": RECORD
        })
    }

    fn success(expires_at: DateTime<Utc>) -> Value {
        let expires_at = timestamp(expires_at);
        json!({
            "protocol": PRESENT_RPC_PROTOCOL,
            "presentation": {
                "url": "https://playback.example/session/master.m3u8",
                "media_type": "application/vnd.apple.mpegurl",
                "expires_at": expires_at,
                "guarantees": {
                    "finite": true,
                    "random_access": true,
                    "reconnect": true,
                    "stable_lifetime": {"until": expires_at}
                }
            }
        })
    }

    type RecordedRequests = Arc<Mutex<Vec<(AxumHeaderMap, Vec<u8>)>>>;

    #[derive(Clone)]
    struct ServerState {
        handshake: Value,
        execution_status: AxumStatusCode,
        execution: Value,
        requests: RecordedRequests,
        handshake_attempts: Arc<AtomicUsize>,
        execution_attempts: Arc<AtomicUsize>,
    }

    async fn handshake_handler(State(state): State<ServerState>) -> Response {
        state.handshake_attempts.fetch_add(1, Ordering::SeqCst);
        json_response(AxumStatusCode::OK, &state.handshake)
    }

    async fn execution_handler(
        State(state): State<ServerState>,
        headers: AxumHeaderMap,
        body: Bytes,
    ) -> Response {
        state.execution_attempts.fetch_add(1, Ordering::SeqCst);
        state
            .requests
            .lock()
            .unwrap()
            .push((headers, body.to_vec()));
        json_response(state.execution_status, &state.execution)
    }

    fn json_response(status: AxumStatusCode, value: &Value) -> Response {
        Response::builder()
            .status(status)
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(value).expect("serialize response"),
            ))
            .expect("valid response")
    }

    async fn spawn(state: ServerState) -> String {
        let app = Router::new()
            .route("/v2/present/handshake", get(handshake_handler))
            .route("/v2/present", post(execution_handler))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let address = listener.local_addr().expect("test listener address");
        tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .expect("serve RPC test app");
        });
        format!("http://{address}")
    }

    #[test]
    fn canonical_request_and_idempotency_are_stable_for_one_logical_request() {
        let context = context();
        let expires_at = Utc::now() + ChronoDuration::hours(2);
        let (asset, materials) = split_asset(&context, expires_at);
        let presenter = presenter("https://presenter.example", materials);

        let first = presenter
            .build_wire_request(&asset, &requirements(), &context)
            .expect("first buffered request");
        let second = presenter
            .build_wire_request(&asset, &requirements(), &context)
            .expect("second buffered request");
        assert_eq!(first.bytes, second.bytes);
        assert_eq!(first.idempotency_key, second.idempotency_key);
        assert!(first.idempotency_key.starts_with("sha256:"));

        let decoded: Value = serde_json::from_slice(&first.bytes).expect("canonical JSON");
        assert_eq!(canonical_json_bytes(&decoded).unwrap(), first.bytes);
        assert_eq!(
            decoded["asset"]["representations"][0]["source"]["allowed_recipient"],
            "https://presenter.example"
        );
        assert_eq!(
            decoded["asset"]["representations"][1]["source"]["allowed_recipient"],
            "https://presenter.example"
        );
    }

    #[tokio::test]
    async fn trusted_handshake_and_execution_are_each_one_attempt() {
        let expires_at = Utc::now() + ChronoDuration::hours(2);
        let state = ServerState {
            handshake: handshake(),
            execution_status: AxumStatusCode::OK,
            execution: success(expires_at),
            requests: Arc::new(Mutex::new(Vec::new())),
            handshake_attempts: Arc::new(AtomicUsize::new(0)),
            execution_attempts: Arc::new(AtomicUsize::new(0)),
        };
        let origin = spawn(state.clone()).await;
        let binding =
            RpcPresenterClient::new(config(&origin), &TestSecrets).expect("valid RPC binding");
        let context = context();
        binding
            .validate_handshake(&context)
            .await
            .expect("trusted handshake");
        let (asset, materials) = split_asset(&context, expires_at);
        let presenter = RpcPresenter::with_materializer(
            binding,
            Arc::new(TestMaterializer {
                materials,
                calls: AtomicUsize::new(0),
                requested_effects: Mutex::new(Vec::new()),
            }),
        );
        let presentation = presenter
            .present(&asset, &requirements(), &context)
            .await
            .expect("valid RPC presentation");

        assert_eq!(state.handshake_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(state.execution_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(presentation.expires_at, Some(expires_at));
        let requests = state.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]
                .0
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer rpc-secret-sentinel")
        );
        assert_eq!(
            requests[0]
                .0
                .get(ACCEPT)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        assert!(requests[0].0.contains_key("Idempotency-Key"));
        assert_eq!(
            canonical_json_bytes(&serde_json::from_slice::<Value>(&requests[0].1).unwrap())
                .unwrap(),
            requests[0].1
        );
    }

    #[tokio::test]
    async fn handshake_cannot_self_assert_identity_or_guarantees() {
        let mut mismatched = handshake();
        mismatched["artifact_digest"] = Value::String(EVIDENCE.into());
        mismatched["guarantees"] = json!({"finite": true});
        let state = ServerState {
            handshake: mismatched,
            execution_status: AxumStatusCode::OK,
            execution: json!({}),
            requests: Arc::new(Mutex::new(Vec::new())),
            handshake_attempts: Arc::new(AtomicUsize::new(0)),
            execution_attempts: Arc::new(AtomicUsize::new(0)),
        };
        let origin = spawn(state).await;
        let binding =
            RpcPresenterClient::new(config(origin), &TestSecrets).expect("valid RPC binding");
        assert_eq!(
            binding
                .validate_handshake(&context())
                .await
                .expect_err("untrusted handshake claim must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );
    }

    #[test]
    fn exhaustive_error_table_and_mismatches_are_local() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(RETRY_AFTER, HeaderValue::from_static("2"));
        let cases = [
            (
                400,
                "invalid_request",
                PortErrorKind::ContractViolation,
                false,
            ),
            (
                401,
                "unauthorized",
                PortErrorKind::UnauthorizedUpstream,
                false,
            ),
            (403, "forbidden", PortErrorKind::UnauthorizedUpstream, false),
            (
                409,
                "idempotency_conflict",
                PortErrorKind::ContractViolation,
                false,
            ),
            (
                422,
                "requirements_unsatisfied",
                PortErrorKind::RequirementsUnsatisfied,
                false,
            ),
            (429, "overloaded", PortErrorKind::Unavailable, true),
            (500, "internal_error", PortErrorKind::UpstreamFailure, false),
            (
                502,
                "upstream_failure",
                PortErrorKind::UpstreamFailure,
                true,
            ),
            (503, "unavailable", PortErrorKind::Unavailable, true),
            (
                504,
                "deadline_exceeded",
                PortErrorKind::DeadlineExceeded,
                true,
            ),
        ];
        for (status, code, expected_kind, retryable) in cases {
            let body = serde_json::to_vec(&json!({
                "protocol": PRESENT_RPC_PROTOCOL,
                "code": code
            }))
            .unwrap();
            let error = decode_rpc_error(StatusCode::from_u16(status).unwrap(), &headers, &body);
            assert_eq!(error.kind(), expected_kind);
            assert_eq!(error.attempt_observation().is_some(), retryable);
        }

        let mismatch = serde_json::to_vec(&json!({
            "protocol": PRESENT_RPC_PROTOCOL,
            "code": "unavailable"
        }))
        .unwrap();
        assert_eq!(
            decode_rpc_error(StatusCode::BAD_REQUEST, &headers, &mismatch).kind(),
            PortErrorKind::ContractViolation
        );
    }

    #[test]
    fn result_validation_rejects_origin_guarantee_and_expiry_mismatch() {
        let context = context();
        let expires_at = Utc::now() + ChronoDuration::hours(2);
        let (_asset, materials) = split_asset(&context, expires_at);
        let presenter = presenter("https://presenter.example", materials);
        let headers =
            HeaderMap::from_iter([(CONTENT_TYPE, HeaderValue::from_static("application/json"))]);

        let mut wrong_origin = success(expires_at);
        wrong_origin["presentation"]["url"] = "https://evil.example/master.m3u8".into();
        let response = BoundedResponse {
            status: StatusCode::OK,
            headers: headers.clone(),
            body: serde_json::to_vec(&wrong_origin).unwrap(),
        };
        assert_eq!(
            presenter
                .decode_success(response, &requirements(), &context)
                .expect_err("playback origin must be constrained")
                .kind(),
            PortErrorKind::ContractViolation
        );

        let mut wrong_guarantee = success(expires_at);
        wrong_guarantee["presentation"]["guarantees"]["reconnect"] = false.into();
        let response = BoundedResponse {
            status: StatusCode::OK,
            headers: headers.clone(),
            body: serde_json::to_vec(&wrong_guarantee).unwrap(),
        };
        assert_eq!(
            presenter
                .decode_success(response, &requirements(), &context)
                .expect_err("weakened guarantee must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );

        let mut wrong_expiry = success(expires_at);
        wrong_expiry["presentation"]["guarantees"]["stable_lifetime"]["until"] =
            timestamp(expires_at + ChronoDuration::seconds(1)).into();
        let response = BoundedResponse {
            status: StatusCode::OK,
            headers,
            body: serde_json::to_vec(&wrong_expiry).unwrap(),
        };
        assert_eq!(
            presenter
                .decode_success(response, &requirements(), &context)
                .expect_err("expiry mismatch must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );
    }

    #[test]
    fn secrets_and_transport_locations_are_redacted_from_debug() {
        let config = config("https://rpc-transport-sentinel.invalid");
        assert!(!format!("{config:?}").contains("env://PRESENTER_TOKEN"));
        let binding = RpcPresenterClient::new(config, &TestSecrets).expect("valid binding");
        let debug = format!("{binding:?}");
        assert!(!debug.contains("rpc-transport-sentinel.invalid"));
        assert!(!debug.contains("rpc-secret-sentinel"));
    }
}
