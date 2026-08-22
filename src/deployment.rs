use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::admission::ImplementationAdmissionLimit;
use crate::domain::{
    CancellationToken, Effect, EffectSet, IdempotencySeed, PresentationRequirements,
    RequestContext, RequestVault, RequirementLevel,
};
use crate::registry::{
    AvailabilitySnapshot, AvailabilityState, AvailabilityStatus, CapabilityDefinition,
    ConformanceRecord, DeploymentBinding, DescriptorKey, HostingBinding, ImplementationDescriptor,
    Preset, RegistryBuildError, RegistryBuildInput, RegistrySnapshot, TrustStore,
};
use crate::resolver::{ResolverConfigError, WrapperAuthorization, MAX_WRAPPER_RESPONSE_BYTES};
use crate::rpc_presenter::{
    RpcAuthorization, RpcPresenterClient, RpcPresenterConfigError, SecretResolver,
};

pub const DEPLOYMENT_VERSION: &str = "2";
pub const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024;
pub const TRUST_ARTIFACT_BUNDLE_VERSION: &str = "stream-prism-trust/1";
pub const MAX_TRUST_ARTIFACT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TRUST_ARTIFACT_ENTRIES: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationalLimits {
    pub total_deadline_ms: u64,
    pub attempts: u8,
    pub global_inflight: usize,
    pub retry_base_delay_ms: u64,
    pub retry_max_delay_ms: u64,
    pub retry_after_cap_ms: u64,
}

impl Default for OperationalLimits {
    fn default() -> Self {
        Self {
            total_deadline_ms: 30_000,
            attempts: 3,
            global_inflight: 128,
            retry_base_delay_ms: 100,
            retry_max_delay_ms: 1_000,
            retry_after_cap_ms: 2_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CircuitLimits {
    pub failure_threshold: u16,
    pub open_duration_ms: u64,
}

impl Default for CircuitLimits {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            open_duration_ms: 30_000,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RuntimeHosting {
    Builtin { entrypoint: String },
    Rpc { endpoint_origin: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationalBinding {
    pub descriptor: DescriptorKey,
    pub hosting: RuntimeHosting,
    pub builtin_config: Option<BuiltinRuntimeConfig>,
    pub secret_ref: Option<String>,
    pub effects: EffectSet,
    pub admission: ImplementationAdmissionLimit,
    pub circuit: CircuitLimits,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BuiltinRuntimeConfig {
    YtDlpHttp(YtDlpHttpRuntimeConfig),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct YtDlpHttpRuntimeConfig {
    pub wrapper_origin: String,
    pub action_path: String,
    pub allowed_resource_hosts: BTreeSet<String>,
    pub allowed_source_origins: BTreeSet<String>,
    pub allowed_source_host_suffixes: BTreeSet<String>,
    pub allowed_source_headers: BTreeSet<String>,
    pub maximum_response_bytes: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeploymentPreset {
    pub name: String,
    pub requirements: PresentationRequirements,
    pub ordered_implementations: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ValidatedDeployment {
    pub limits: OperationalLimits,
    pub bindings: BTreeMap<String, OperationalBinding>,
    pub presets: BTreeMap<String, DeploymentPreset>,
    pub default_play_preset: String,
    pub trusted_definition_digests: BTreeSet<String>,
    pub trusted_record_digests: BTreeSet<String>,
    pub allowed_playback_origins: BTreeSet<String>,
    pub secrets: ResolvedSecrets,
    registry: RegistrySnapshot,
}

#[derive(Clone)]
pub struct ReadyDeployment {
    deployment: Arc<ValidatedDeployment>,
    availability: Arc<AvailabilityState>,
    rpc_presenters: Arc<BTreeMap<DescriptorKey, Arc<RpcPresenterClient>>>,
}

impl fmt::Debug for ReadyDeployment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadyDeployment")
            .field("deployment", &self.deployment)
            .field("availability", &self.availability.snapshot())
            .field("rpc_presenter_count", &self.rpc_presenters.len())
            .finish()
    }
}

/// A separately distributed, content-addressed set of capability claims.
/// Deployment policy may trust and bind these claims, but cannot synthesize
/// them from runtime endpoints or handshakes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedArtifactBundle {
    pub version: String,
    pub definitions: Vec<CapabilityDefinition>,
    pub descriptors: Vec<ImplementationDescriptor>,
    pub conformance_records: Vec<ConformanceRecord>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeploymentErrorCode {
    Io,
    TooLarge,
    Syntax,
    UnsupportedVersion,
    InvalidValue,
    Duplicate,
    MissingReference,
    MissingSecret,
    RegistryMismatch,
    HandshakeMismatch,
}

#[derive(Clone, Eq, PartialEq)]
pub struct DeploymentError {
    pub code: DeploymentErrorCode,
    pub path: String,
    pub message: &'static str,
}

impl fmt::Debug for DeploymentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeploymentError")
            .field("code", &self.code)
            .field("path", &self.path)
            .field("message", &self.message)
            .finish()
    }
}

impl fmt::Display for DeploymentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for DeploymentError {}

#[derive(Clone)]
pub struct ResolvedSecrets(Arc<BTreeMap<String, SecretValue>>);

#[derive(Clone)]
struct SecretValue(String);

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Debug for ResolvedSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedSecrets")
            .field("count", &self.0.len())
            .finish()
    }
}

impl PartialEq for ResolvedSecrets {
    fn eq(&self, other: &Self) -> bool {
        self.0.keys().eq(other.0.keys())
    }
}

impl Eq for ResolvedSecrets {}

impl SecretResolver for ResolvedSecrets {
    fn resolve(&self, secret_ref: &str) -> Result<RpcAuthorization, RpcPresenterConfigError> {
        let value = self
            .0
            .get(secret_ref)
            .ok_or(RpcPresenterConfigError::SecretResolutionFailed)?;
        RpcAuthorization::bearer(&value.0)
    }
}

impl ResolvedSecrets {
    pub(crate) fn wrapper_authorization(
        &self,
        secret_ref: &str,
    ) -> Result<WrapperAuthorization, ResolverConfigError> {
        let value = self
            .0
            .get(secret_ref)
            .ok_or(ResolverConfigError::WrapperAuthorization)?;
        WrapperAuthorization::bearer(&value.0)
    }
}

pub trait Environment: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessEnvironment;

impl Environment for ProcessEnvironment {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

pub fn load_deployment(
    path: &Path,
    environment: &dyn Environment,
) -> Result<ValidatedDeployment, DeploymentError> {
    let bytes = read_bounded_file(
        path,
        MAX_CONFIG_BYTES,
        "config",
        "configuration cannot be read",
        "configuration exceeds the size limit",
    )?;
    let raw = parse_deployment_document(&bytes)?;
    let bundle_path = resolve_bundle_path(path, &raw.trust.artifact_bundle)?;
    let artifact_bytes = read_bounded_file(
        &bundle_path,
        MAX_TRUST_ARTIFACT_BYTES,
        "trust.artifact_bundle",
        "trusted artifact bundle cannot be read",
        "trusted artifact bundle exceeds the size limit",
    )?;
    let bundle = parse_trusted_artifact_bundle(&artifact_bytes)?;
    validate_deployment(raw, bundle, environment)
}

pub fn parse_deployment(
    config_bytes: &[u8],
    artifact_bytes: &[u8],
    environment: &dyn Environment,
) -> Result<ValidatedDeployment, DeploymentError> {
    let raw = parse_deployment_document(config_bytes)?;
    validate_bundle_reference(&raw.trust.artifact_bundle)?;
    let bundle = parse_trusted_artifact_bundle(artifact_bytes)?;
    validate_deployment(raw, bundle, environment)
}

fn parse_deployment_document(bytes: &[u8]) -> Result<RawDeployment, DeploymentError> {
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(error(
            "config",
            DeploymentErrorCode::TooLarge,
            "configuration exceeds the size limit",
        ));
    }
    let raw: RawDeployment = serde_yaml::from_slice(bytes).map_err(|_| {
        error(
            "config",
            DeploymentErrorCode::Syntax,
            "configuration syntax or fields are invalid",
        )
    })?;
    Ok(raw)
}

fn parse_trusted_artifact_bundle(bytes: &[u8]) -> Result<TrustedArtifactBundle, DeploymentError> {
    if bytes.len() > MAX_TRUST_ARTIFACT_BYTES {
        return Err(error(
            "trust.artifact_bundle",
            DeploymentErrorCode::TooLarge,
            "trusted artifact bundle exceeds the size limit",
        ));
    }
    let bundle: TrustedArtifactBundle = serde_json::from_slice(bytes).map_err(|_| {
        error(
            "trust.artifact_bundle",
            DeploymentErrorCode::Syntax,
            "trusted artifact bundle syntax or fields are invalid",
        )
    })?;
    if bundle.version != TRUST_ARTIFACT_BUNDLE_VERSION
        || bundle.definitions.is_empty()
        || bundle.descriptors.is_empty()
        || bundle.conformance_records.is_empty()
        || bundle.definitions.len() > MAX_TRUST_ARTIFACT_ENTRIES
        || bundle.descriptors.len() > MAX_TRUST_ARTIFACT_ENTRIES
        || bundle.conformance_records.len() > MAX_TRUST_ARTIFACT_ENTRIES
    {
        return Err(error(
            "trust.artifact_bundle",
            DeploymentErrorCode::InvalidValue,
            "trusted artifact bundle version or bounds are invalid",
        ));
    }
    if bundle.definitions.iter().any(|definition| {
        definition.provenance != crate::registry::DefinitionProvenance::OperatorTrustStore
    }) || bundle.conformance_records.iter().any(|record| {
        !matches!(
            &record.trust_proof,
            crate::registry::RecordTrustProof::Allowlisted
        )
    }) {
        return Err(error(
            "trust.artifact_bundle",
            DeploymentErrorCode::InvalidValue,
            "external artifacts require operator provenance and allowlist trust",
        ));
    }
    Ok(bundle)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDeployment {
    version: String,
    #[serde(default)]
    limits: RawOperationalLimits,
    trust: RawTrustStore,
    policies: RawPolicies,
    bindings: Vec<RawBinding>,
    presets: Vec<RawPreset>,
    default_play_preset: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawOperationalLimits {
    total_deadline_ms: Option<u64>,
    attempts: Option<u8>,
    global_inflight: Option<usize>,
    retry_base_delay_ms: Option<u64>,
    retry_max_delay_ms: Option<u64>,
    retry_after_cap_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTrustStore {
    artifact_bundle: String,
    definition_digests: Vec<String>,
    conformance_record_digests: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPolicies {
    allowed_playback_origins: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBinding {
    implementation_id: String,
    revision: String,
    hosting: RawHosting,
    #[serde(default)]
    secret_ref: Option<String>,
    #[serde(default)]
    effects: Vec<RawEffect>,
    #[serde(default)]
    admission: RawAdmission,
    #[serde(default)]
    circuit: RawCircuit,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBuiltinRuntimeConfig {
    wrapper_origin: String,
    action_path: String,
    allowed_resource_hosts: Vec<String>,
    allowed_source_origins: Vec<String>,
    #[serde(default)]
    allowed_source_host_suffixes: Vec<String>,
    #[serde(default)]
    allowed_source_headers: Vec<String>,
    #[serde(default = "default_wrapper_response_bytes")]
    maximum_response_bytes: usize,
}

fn default_wrapper_response_bytes() -> usize {
    MAX_WRAPPER_RESPONSE_BYTES
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RawHosting {
    Builtin {
        entrypoint: String,
        #[serde(default)]
        config: Option<RawBuiltinRuntimeConfig>,
    },
    Rpc {
        endpoint_origin: String,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawEffect {
    Network,
    Compute,
    Storage,
    Secret,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawAdmission {
    inflight: usize,
    queue: usize,
}

impl Default for RawAdmission {
    fn default() -> Self {
        Self {
            inflight: 16,
            queue: 64,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawCircuit {
    failure_threshold: u16,
    open_duration_ms: u64,
}

impl Default for RawCircuit {
    fn default() -> Self {
        let value = CircuitLimits::default();
        Self {
            failure_threshold: value.failure_threshold,
            open_duration_ms: value.open_duration_ms,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPreset {
    name: String,
    ordered_implementations: Vec<String>,
    requirements: RawRequirements,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequirements {
    accepted_media_types: Vec<String>,
    finite: RawRequirementLevel,
    random_access: RawRequirementLevel,
    reconnect: RawRequirementLevel,
    minimum_lifetime_seconds: u64,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RawRequirementLevel {
    Any,
    Required,
}

fn validate_deployment(
    raw: RawDeployment,
    artifact_bundle: TrustedArtifactBundle,
    environment: &dyn Environment,
) -> Result<ValidatedDeployment, DeploymentError> {
    if raw.version != DEPLOYMENT_VERSION {
        return Err(error(
            "version",
            DeploymentErrorCode::UnsupportedVersion,
            "deployment version must be 2",
        ));
    }
    let defaults = OperationalLimits::default();
    let limits = OperationalLimits {
        total_deadline_ms: raw
            .limits
            .total_deadline_ms
            .unwrap_or(defaults.total_deadline_ms),
        attempts: raw.limits.attempts.unwrap_or(defaults.attempts),
        global_inflight: raw
            .limits
            .global_inflight
            .unwrap_or(defaults.global_inflight),
        retry_base_delay_ms: raw
            .limits
            .retry_base_delay_ms
            .unwrap_or(defaults.retry_base_delay_ms),
        retry_max_delay_ms: raw
            .limits
            .retry_max_delay_ms
            .unwrap_or(defaults.retry_max_delay_ms),
        retry_after_cap_ms: raw
            .limits
            .retry_after_cap_ms
            .unwrap_or(defaults.retry_after_cap_ms),
    };
    validate_limits(&limits)?;

    let trusted_definition_digests =
        validate_digest_set(raw.trust.definition_digests, "trust.definition_digests")?;
    let trusted_record_digests = validate_digest_set(
        raw.trust.conformance_record_digests,
        "trust.conformance_record_digests",
    )?;
    if trusted_definition_digests.is_empty() || trusted_record_digests.is_empty() {
        return Err(error(
            "trust",
            DeploymentErrorCode::MissingReference,
            "trusted definitions and conformance records are required",
        ));
    }
    let allowed_playback_origins = raw
        .policies
        .allowed_playback_origins
        .into_iter()
        .map(|origin| {
            normalize_origin(&origin).ok_or_else(|| {
                error(
                    "policies.allowed_playback_origins",
                    DeploymentErrorCode::InvalidValue,
                    "playback origin is invalid",
                )
            })
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    if allowed_playback_origins.is_empty() {
        return Err(error(
            "policies",
            DeploymentErrorCode::InvalidValue,
            "playback origins cannot be empty",
        ));
    }

    validate_bundle_reference(&raw.trust.artifact_bundle)?;

    let mut bindings = BTreeMap::new();
    let mut registry_bindings = Vec::new();
    let mut secrets = BTreeMap::new();
    for (index, binding) in raw.bindings.into_iter().enumerate() {
        let path = format!("bindings[{index}]");
        crate::domain::validate_trusted_identifier(&binding.implementation_id).map_err(|_| {
            error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "implementation ID is invalid",
            )
        })?;
        crate::domain::validate_revision(&binding.revision).map_err(|_| {
            error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "implementation revision is invalid",
            )
        })?;
        let (hosting, builtin_config) = match binding.hosting {
            RawHosting::Builtin { entrypoint, config } => {
                if entrypoint.is_empty() || entrypoint.len() > 128 {
                    return Err(error(
                        &path,
                        DeploymentErrorCode::InvalidValue,
                        "builtin hosting is invalid",
                    ));
                }
                let builtin_config = config
                    .map(|config| validate_builtin_runtime(config, &entrypoint, &path))
                    .transpose()?;
                (RuntimeHosting::Builtin { entrypoint }, builtin_config)
            }
            RawHosting::Rpc { endpoint_origin } => (
                RuntimeHosting::Rpc {
                    endpoint_origin: normalize_origin(&endpoint_origin).ok_or_else(|| {
                        error(
                            &path,
                            DeploymentErrorCode::InvalidValue,
                            "RPC origin is invalid",
                        )
                    })?,
                },
                None,
            ),
        };
        let effects =
            EffectSet::from_effects(binding.effects.into_iter().map(|effect| match effect {
                RawEffect::Network => Effect::Network,
                RawEffect::Compute => Effect::Compute,
                RawEffect::Storage => Effect::Storage,
                RawEffect::Secret => Effect::Secret,
            }));
        if matches!(hosting, RuntimeHosting::Rpc { .. }) && !effects.contains(Effect::Network) {
            return Err(error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "RPC hosting requires the network effect",
            ));
        }
        if binding.secret_ref.is_some() != effects.contains(Effect::Secret) {
            return Err(error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "secret reference and secret effect must agree",
            ));
        }
        if !(1..=1024).contains(&binding.admission.inflight)
            || binding.admission.inflight > limits.global_inflight
            || binding.admission.queue > 4096
            || !(1..=100).contains(&binding.circuit.failure_threshold)
            || !(1_000..=300_000).contains(&binding.circuit.open_duration_ms)
        {
            return Err(error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "operational bounds are invalid",
            ));
        }
        if let Some(secret_ref) = &binding.secret_ref {
            let name = parse_env_ref(secret_ref).ok_or_else(|| {
                error(
                    &format!("{path}.secret_ref"),
                    DeploymentErrorCode::InvalidValue,
                    "secret reference must use env://NAME",
                )
            })?;
            let value = environment
                .get(name)
                .filter(|value| !value.is_empty() && value.len() <= 8192)
                .ok_or_else(|| {
                    error(
                        &format!("{path}.secret_ref"),
                        DeploymentErrorCode::MissingSecret,
                        "referenced environment secret is unavailable",
                    )
                })?;
            secrets.insert(secret_ref.clone(), SecretValue(value));
        }
        let id = binding.implementation_id.clone();
        let registry_hosting = match &hosting {
            RuntimeHosting::Builtin { entrypoint } => HostingBinding::Builtin {
                entrypoint: entrypoint.clone(),
            },
            RuntimeHosting::Rpc { endpoint_origin } => HostingBinding::Rpc {
                endpoint_origin: endpoint_origin.clone(),
                secret_ref: binding.secret_ref.clone(),
            },
        };
        let descriptor = DescriptorKey {
            implementation_id: id.clone(),
            revision: binding.revision,
        };
        registry_bindings.push(DeploymentBinding {
            descriptor: descriptor.clone(),
            enabled: true,
            hosting: registry_hosting,
            effect_grants: effects.clone(),
            order: index as u32,
        });
        if bindings
            .insert(
                id.clone(),
                OperationalBinding {
                    descriptor,
                    hosting,
                    builtin_config,
                    secret_ref: binding.secret_ref,
                    effects,
                    admission: ImplementationAdmissionLimit {
                        inflight: binding.admission.inflight,
                        queue: binding.admission.queue,
                    },
                    circuit: CircuitLimits {
                        failure_threshold: binding.circuit.failure_threshold,
                        open_duration_ms: binding.circuit.open_duration_ms,
                    },
                },
            )
            .is_some()
        {
            return Err(error(
                &path,
                DeploymentErrorCode::Duplicate,
                "implementation binding is duplicated",
            ));
        }
    }
    if bindings.is_empty() {
        return Err(error(
            "bindings",
            DeploymentErrorCode::MissingReference,
            "at least one binding is required",
        ));
    }

    let mut presets = BTreeMap::new();
    let mut registry_presets = Vec::new();
    for (index, preset) in raw.presets.into_iter().enumerate() {
        let path = format!("presets[{index}]");
        crate::domain::validate_trusted_identifier(&preset.name).map_err(|_| {
            error(
                &path,
                DeploymentErrorCode::InvalidValue,
                "preset name is invalid",
            )
        })?;
        if preset.ordered_implementations.is_empty()
            || preset.ordered_implementations.len() > 64
            || preset
                .ordered_implementations
                .iter()
                .any(|id| !bindings.contains_key(id))
            || preset
                .ordered_implementations
                .iter()
                .collect::<BTreeSet<_>>()
                .len()
                != preset.ordered_implementations.len()
        {
            return Err(error(
                &path,
                DeploymentErrorCode::MissingReference,
                "preset candidates are invalid",
            ));
        }
        let requirements = validate_requirements(preset.requirements, &path)?;
        let name = preset.name.clone();
        registry_presets.push(Preset {
            name: name.clone(),
            requirements: requirements.clone(),
            ordered_implementations: preset.ordered_implementations.clone(),
        });
        if presets
            .insert(
                name.clone(),
                DeploymentPreset {
                    name,
                    requirements,
                    ordered_implementations: preset.ordered_implementations,
                },
            )
            .is_some()
        {
            return Err(error(
                &path,
                DeploymentErrorCode::Duplicate,
                "preset is duplicated",
            ));
        }
    }
    if !presets.contains_key(&raw.default_play_preset) {
        return Err(error(
            "default_play_preset",
            DeploymentErrorCode::MissingReference,
            "default preset does not exist",
        ));
    }

    let mut registry = RegistrySnapshot::build(RegistryBuildInput {
        definitions: artifact_bundle.definitions,
        descriptors: artifact_bundle.descriptors,
        conformance_records: artifact_bundle.conformance_records,
        bindings: registry_bindings,
        presets: registry_presets,
        trust_store: TrustStore {
            trusted_definition_digests: trusted_definition_digests.clone(),
            allowlisted_record_digests: trusted_record_digests.clone(),
            signed_record_attestations: BTreeSet::new(),
        },
    })
    .map_err(map_registry_build_error)?;

    let secrets = ResolvedSecrets(Arc::new(secrets));
    validate_runtime_bindings(&bindings, &registry, &allowed_playback_origins, &secrets)?;
    let deployment_fingerprint = effective_deployment_fingerprint(
        &limits,
        &bindings,
        &raw.default_play_preset,
        &allowed_playback_origins,
    );
    registry.bind_effective_deployment(&deployment_fingerprint);

    Ok(ValidatedDeployment {
        limits,
        bindings,
        presets,
        default_play_preset: raw.default_play_preset,
        trusted_definition_digests,
        trusted_record_digests,
        allowed_playback_origins,
        secrets,
        registry,
    })
}

fn validate_builtin_runtime(
    value: RawBuiltinRuntimeConfig,
    entrypoint: &str,
    path: &str,
) -> Result<BuiltinRuntimeConfig, DeploymentError> {
    if entrypoint != crate::resolver::YT_DLP_BUILTIN_ENTRYPOINT {
        return Err(error(
            path,
            DeploymentErrorCode::InvalidValue,
            "builtin config is not supported by this entrypoint",
        ));
    }
    let RawBuiltinRuntimeConfig {
        wrapper_origin,
        action_path,
        allowed_resource_hosts,
        allowed_source_origins,
        allowed_source_host_suffixes,
        allowed_source_headers,
        maximum_response_bytes,
    } = value;
    let wrapper_origin = normalize_origin(&wrapper_origin).ok_or_else(|| {
        error(
            path,
            DeploymentErrorCode::InvalidValue,
            "yt-dlp wrapper origin is invalid",
        )
    })?;
    let allowed_resource_hosts = allowed_resource_hosts
        .into_iter()
        .map(|host| {
            normalize_host(&host).ok_or_else(|| {
                error(
                    path,
                    DeploymentErrorCode::InvalidValue,
                    "yt-dlp resource host is invalid",
                )
            })
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    if !action_path.starts_with('/')
        || action_path.starts_with("//")
        || action_path.len() > crate::domain::MAX_URL_BYTES
        || action_path.contains(['?', '#'])
    {
        return Err(error(
            path,
            DeploymentErrorCode::InvalidValue,
            "yt-dlp wrapper action path is invalid",
        ));
    }
    let allowed_source_origins = allowed_source_origins
        .into_iter()
        .map(|origin| {
            normalize_origin(&origin).ok_or_else(|| {
                error(
                    path,
                    DeploymentErrorCode::InvalidValue,
                    "yt-dlp source origin is invalid",
                )
            })
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let allowed_source_host_suffixes = allowed_source_host_suffixes
        .into_iter()
        .map(|host| {
            normalize_host(&host).ok_or_else(|| {
                error(
                    path,
                    DeploymentErrorCode::InvalidValue,
                    "yt-dlp source host suffix is invalid",
                )
            })
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    if allowed_resource_hosts.is_empty()
        || (allowed_source_origins.is_empty() && allowed_source_host_suffixes.is_empty())
    {
        return Err(error(
            path,
            DeploymentErrorCode::InvalidValue,
            "yt-dlp source policy cannot be empty",
        ));
    }
    if maximum_response_bytes == 0
        || maximum_response_bytes > MAX_WRAPPER_RESPONSE_BYTES
        || allowed_source_headers.len() > 32
    {
        return Err(error(
            path,
            DeploymentErrorCode::InvalidValue,
            "yt-dlp runtime bounds are invalid",
        ));
    }
    let allowed_source_headers = allowed_source_headers
        .into_iter()
        .map(|header| {
            if header.is_empty()
                || header.len() > 128
                || header
                    .bytes()
                    .any(|byte| !byte.is_ascii_alphanumeric() && byte != b'-')
            {
                Err(error(
                    path,
                    DeploymentErrorCode::InvalidValue,
                    "yt-dlp allowed source header is invalid",
                ))
            } else {
                Ok(header.to_ascii_lowercase())
            }
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(BuiltinRuntimeConfig::YtDlpHttp(YtDlpHttpRuntimeConfig {
        wrapper_origin,
        action_path,
        allowed_resource_hosts,
        allowed_source_origins,
        allowed_source_host_suffixes,
        allowed_source_headers,
        maximum_response_bytes,
    }))
}

fn validate_runtime_bindings(
    bindings: &BTreeMap<String, OperationalBinding>,
    registry: &RegistrySnapshot,
    allowed_playback_origins: &BTreeSet<String>,
    secrets: &ResolvedSecrets,
) -> Result<(), DeploymentError> {
    let mut resolver_count = 0_usize;
    let mut renderer_count = 0_usize;
    for (implementation_id, binding) in bindings {
        let descriptor = registry.descriptor(&binding.descriptor).ok_or_else(|| {
            error(
                &format!("bindings.{implementation_id}"),
                DeploymentErrorCode::RegistryMismatch,
                "trusted descriptor is missing",
            )
        })?;
        let port = descriptor.port();
        match port {
            crate::ports::PortKind::Resolve => resolver_count += 1,
            crate::ports::PortKind::Present => {}
            crate::ports::PortKind::Render => renderer_count += 1,
        }
        let compatible = match (&binding.hosting, &binding.builtin_config, port) {
            (
                RuntimeHosting::Builtin { entrypoint },
                Some(BuiltinRuntimeConfig::YtDlpHttp(runtime)),
                crate::ports::PortKind::Resolve,
            ) if entrypoint == crate::resolver::YT_DLP_BUILTIN_ENTRYPOINT => {
                let wrapper_authorization = binding
                    .secret_ref
                    .as_deref()
                    .map(|secret_ref| secrets.wrapper_authorization(secret_ref))
                    .transpose();
                wrapper_authorization
                    .and_then(|wrapper_authorization| {
                        crate::resolver::YtDlpResolver::from_snapshot(
                            registry,
                            &binding.descriptor,
                            runtime.wrapper_origin.clone(),
                            runtime.action_path.clone(),
                            runtime.allowed_resource_hosts.clone(),
                            runtime.allowed_source_origins.clone(),
                            runtime.allowed_source_host_suffixes.clone(),
                            runtime.allowed_source_headers.clone(),
                            runtime.maximum_response_bytes,
                            wrapper_authorization,
                        )
                        .map(|_| ())
                    })
                    .is_ok()
            }
            (RuntimeHosting::Builtin { entrypoint }, None, crate::ports::PortKind::Present) => {
                entrypoint == crate::presenter::DIRECT_BUILTIN_ENTRYPOINT
                    && crate::presenter::DirectPresenter::validate_snapshot_compatibility(
                        registry,
                        &binding.descriptor,
                        allowed_playback_origins,
                    )
                    .is_ok()
            }
            (RuntimeHosting::Builtin { entrypoint }, None, crate::ports::PortKind::Render) => {
                entrypoint == crate::renderer::SAFE_RENDERER_BUILTIN_ENTRYPOINT
                    && crate::renderer::SafeRenderer::validate_snapshot_compatibility(
                        registry,
                        &binding.descriptor,
                        allowed_playback_origins,
                    )
                    .is_ok()
            }
            (RuntimeHosting::Rpc { .. }, None, crate::ports::PortKind::Present) => true,
            _ => false,
        };
        if !compatible {
            return Err(error(
                &format!("bindings.{implementation_id}"),
                DeploymentErrorCode::RegistryMismatch,
                "hosting entrypoint/config is incompatible with the trusted descriptor",
            ));
        }
    }
    if resolver_count != 1 || renderer_count != 1 {
        return Err(error(
            "bindings",
            DeploymentErrorCode::RegistryMismatch,
            "exactly one Resolve and one Render binding are required",
        ));
    }
    Ok(())
}

fn effective_deployment_fingerprint(
    limits: &OperationalLimits,
    bindings: &BTreeMap<String, OperationalBinding>,
    default_play_preset: &str,
    allowed_playback_origins: &BTreeSet<String>,
) -> String {
    let mut digest = Sha256::new();
    deployment_field(&mut digest, "version", DEPLOYMENT_VERSION);
    deployment_field(&mut digest, "default_play_preset", default_play_preset);
    for (name, value) in [
        ("total_deadline_ms", limits.total_deadline_ms.to_string()),
        ("attempts", limits.attempts.to_string()),
        ("global_inflight", limits.global_inflight.to_string()),
        (
            "retry_base_delay_ms",
            limits.retry_base_delay_ms.to_string(),
        ),
        ("retry_max_delay_ms", limits.retry_max_delay_ms.to_string()),
        ("retry_after_cap_ms", limits.retry_after_cap_ms.to_string()),
    ] {
        deployment_field(&mut digest, name, &value);
    }
    for origin in allowed_playback_origins {
        deployment_field(&mut digest, "allowed_playback_origin", origin);
    }
    for (implementation_id, binding) in bindings {
        deployment_field(&mut digest, "implementation_id", implementation_id);
        deployment_field(&mut digest, "revision", &binding.descriptor.revision);
        match &binding.hosting {
            RuntimeHosting::Builtin { entrypoint } => {
                deployment_field(&mut digest, "hosting", "builtin");
                deployment_field(&mut digest, "entrypoint", entrypoint);
            }
            RuntimeHosting::Rpc { endpoint_origin } => {
                deployment_field(&mut digest, "hosting", "rpc");
                deployment_field(&mut digest, "endpoint_origin", endpoint_origin);
            }
        }
        deployment_field(
            &mut digest,
            "secret_ref",
            binding.secret_ref.as_deref().unwrap_or("none"),
        );
        for effect in binding.effects.iter() {
            deployment_field(
                &mut digest,
                "effect",
                match effect {
                    Effect::Network => "network",
                    Effect::Compute => "compute",
                    Effect::Storage => "storage",
                    Effect::Secret => "secret",
                },
            );
        }
        deployment_field(
            &mut digest,
            "implementation_inflight",
            &binding.admission.inflight.to_string(),
        );
        deployment_field(
            &mut digest,
            "implementation_queue",
            &binding.admission.queue.to_string(),
        );
        deployment_field(
            &mut digest,
            "circuit_failure_threshold",
            &binding.circuit.failure_threshold.to_string(),
        );
        deployment_field(
            &mut digest,
            "circuit_open_duration_ms",
            &binding.circuit.open_duration_ms.to_string(),
        );
        if let Some(BuiltinRuntimeConfig::YtDlpHttp(config)) = &binding.builtin_config {
            deployment_field(&mut digest, "builtin_config", "entrypoint-owned-v1");
            deployment_field(&mut digest, "wrapper_origin", &config.wrapper_origin);
            deployment_field(&mut digest, "action_path", &config.action_path);
            for host in &config.allowed_resource_hosts {
                deployment_field(&mut digest, "allowed_resource_host", host);
            }
            for origin in &config.allowed_source_origins {
                deployment_field(&mut digest, "allowed_source_origin", origin);
            }
            for suffix in &config.allowed_source_host_suffixes {
                deployment_field(&mut digest, "allowed_source_host_suffix", suffix);
            }
            for header in &config.allowed_source_headers {
                deployment_field(&mut digest, "allowed_source_header", header);
            }
            deployment_field(
                &mut digest,
                "maximum_response_bytes",
                &config.maximum_response_bytes.to_string(),
            );
        }
    }
    format!("sha256:{:x}", digest.finalize())
}

fn deployment_field(digest: &mut Sha256, name: &str, value: &str) {
    digest.update((name.len() as u64).to_be_bytes());
    digest.update(name.as_bytes());
    digest.update((value.len() as u64).to_be_bytes());
    digest.update(value.as_bytes());
}

fn validate_limits(limits: &OperationalLimits) -> Result<(), DeploymentError> {
    if !(100..=300_000).contains(&limits.total_deadline_ms)
        || !(1..=5).contains(&limits.attempts)
        || !(1..=4096).contains(&limits.global_inflight)
        || !(10..=2_000).contains(&limits.retry_base_delay_ms)
        || limits.retry_max_delay_ms < limits.retry_base_delay_ms
        || limits.retry_max_delay_ms > 5_000
        || limits.retry_max_delay_ms > limits.total_deadline_ms
        || limits.retry_after_cap_ms > 5_000
    {
        return Err(error(
            "limits",
            DeploymentErrorCode::InvalidValue,
            "global operational bounds are invalid",
        ));
    }
    Ok(())
}

fn validate_digest_set(
    values: Vec<String>,
    path: &str,
) -> Result<BTreeSet<String>, DeploymentError> {
    let mut result = BTreeSet::new();
    for digest in values {
        crate::domain::validate_sha256_digest(&digest).map_err(|_| {
            error(
                path,
                DeploymentErrorCode::InvalidValue,
                "trusted digest is invalid",
            )
        })?;
        if !result.insert(digest) {
            return Err(error(
                path,
                DeploymentErrorCode::Duplicate,
                "trusted digest is duplicated",
            ));
        }
    }
    Ok(result)
}

fn validate_requirements(
    value: RawRequirements,
    path: &str,
) -> Result<PresentationRequirements, DeploymentError> {
    PresentationRequirements::new(
        value.accepted_media_types,
        requirement_level(value.finite),
        requirement_level(value.random_access),
        requirement_level(value.reconnect),
        value.minimum_lifetime_seconds,
    )
    .map_err(|_| {
        error(
            path,
            DeploymentErrorCode::InvalidValue,
            "preset requirements are invalid",
        )
    })
}

fn requirement_level(value: RawRequirementLevel) -> RequirementLevel {
    match value {
        RawRequirementLevel::Any => RequirementLevel::Any,
        RawRequirementLevel::Required => RequirementLevel::Required,
    }
}

impl ValidatedDeployment {
    pub fn registry(&self) -> &RegistrySnapshot {
        &self.registry
    }

    pub fn readiness(&self, availability: &AvailabilitySnapshot) -> Readiness {
        let presets_ready = self.presets.values().all(|preset| {
            preset.ordered_implementations.iter().any(|implementation| {
                self.bindings.get(implementation).is_some_and(|binding| {
                    availability.status(&binding.descriptor) == Some(AvailabilityStatus::Available)
                })
            })
        });
        let fixed_ports_ready = [
            crate::ports::PortKind::Resolve,
            crate::ports::PortKind::Render,
        ]
        .into_iter()
        .all(|port| {
            let mut bindings = self.bindings.values().filter(|binding| {
                self.registry
                    .descriptor(&binding.descriptor)
                    .is_some_and(|descriptor| descriptor.port() == port)
            });
            let Some(binding) = bindings.next() else {
                return false;
            };
            bindings.next().is_none()
                && availability.status(&binding.descriptor) == Some(AvailabilityStatus::Available)
        });
        if presets_ready && fixed_ports_ready {
            Readiness::Ready
        } else {
            Readiness::NotReady
        }
    }

    pub async fn validate_startup(self: Arc<Self>) -> Result<ReadyDeployment, DeploymentError> {
        let deadline = Utc::now()
            + ChronoDuration::milliseconds(
                i64::try_from(self.limits.total_deadline_ms).unwrap_or(i64::MAX),
            );
        let availability_state = Arc::new(self.registry.availability_state());
        let availability = availability_state.snapshot();
        let mut rpc_presenters = BTreeMap::new();
        for (implementation_id, binding) in &self.bindings {
            if !matches!(binding.hosting, RuntimeHosting::Rpc { .. }) {
                continue;
            }
            let client = RpcPresenterClient::from_registry(
                &self.registry,
                &binding.descriptor,
                self.allowed_playback_origins.clone(),
                &self.secrets,
            )
            .map_err(|_| {
                error(
                    &format!("bindings.{implementation_id}"),
                    DeploymentErrorCode::RegistryMismatch,
                    "RPC client cannot be derived from trusted artifacts",
                )
            })?;
            let context = RequestContext {
                correlation_token: "startup-handshake".into(),
                idempotency_seed: IdempotencySeed::from_bytes([0; 32]),
                deadline,
                cancellation: CancellationToken::default(),
                auth_scope_digest:
                    "sha256:0000000000000000000000000000000000000000000000000000000000000000".into(),
                effect_grants: binding.effects.clone(),
                registry_generation: self.registry.generation().clone(),
                availability_generation: availability.generation(),
                vault: RequestVault::new(),
            };
            let proof = client.validate_handshake(&context).await.map_err(|_| {
                error(
                    &format!("bindings.{implementation_id}"),
                    DeploymentErrorCode::HandshakeMismatch,
                    "RPC handshake does not match trusted identity",
                )
            })?;
            if proof.descriptor() != &binding.descriptor
                || proof.registry_generation() != self.registry.generation()
            {
                return Err(error(
                    &format!("bindings.{implementation_id}"),
                    DeploymentErrorCode::HandshakeMismatch,
                    "RPC handshake proof belongs to another trusted snapshot",
                ));
            }
            rpc_presenters.insert(binding.descriptor.clone(), Arc::new(client));
        }
        Ok(ReadyDeployment {
            deployment: self,
            availability: availability_state,
            rpc_presenters: Arc::new(rpc_presenters),
        })
    }
}

impl ReadyDeployment {
    pub fn deployment(&self) -> &ValidatedDeployment {
        &self.deployment
    }

    pub fn registry(&self) -> &RegistrySnapshot {
        self.deployment.registry()
    }

    pub fn rpc_presenter(&self, descriptor: &DescriptorKey) -> Option<Arc<RpcPresenterClient>> {
        self.rpc_presenters.get(descriptor).cloned()
    }

    pub fn availability(&self) -> Arc<AvailabilityState> {
        self.availability.clone()
    }

    pub fn readiness(&self) -> Readiness {
        self.deployment.readiness(&self.availability.snapshot())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    Ready,
    NotReady,
}

impl Readiness {
    pub const fn status_code(self) -> u16 {
        match self {
            Self::Ready => 200,
            Self::NotReady => 503,
        }
    }

    pub const fn safe_code(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotReady => "not_ready",
        }
    }
}

#[derive(Debug, Default)]
pub struct HealthState {
    deployment: Mutex<Option<Arc<ReadyDeployment>>>,
}

impl HealthState {
    pub fn live(&self) -> bool {
        true
    }

    pub fn install(&self, deployment: Arc<ReadyDeployment>) {
        *self.lock() = Some(deployment);
    }

    pub fn clear(&self) {
        *self.lock() = None;
    }

    pub fn ready(&self) -> Readiness {
        self.lock()
            .as_ref()
            .map_or(Readiness::NotReady, |deployment| deployment.readiness())
    }

    fn lock(&self) -> MutexGuard<'_, Option<Arc<ReadyDeployment>>> {
        self.deployment
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn parse_env_ref(value: &str) -> Option<&str> {
    let name = value.strip_prefix("env://")?;
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        || name.as_bytes()[0].is_ascii_digit()
    {
        return None;
    }
    Some(name)
}

fn validate_bundle_reference(value: &str) -> Result<(), DeploymentError> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 4096
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(error(
            "trust.artifact_bundle",
            DeploymentErrorCode::InvalidValue,
            "trusted artifact bundle must be a safe relative path",
        ));
    }
    Ok(())
}

fn resolve_bundle_path(config_path: &Path, reference: &str) -> Result<PathBuf, DeploymentError> {
    validate_bundle_reference(reference)?;
    let canonical_config = fs::canonicalize(config_path).map_err(|_| {
        error(
            "config",
            DeploymentErrorCode::Io,
            "configuration cannot be read",
        )
    })?;
    let base = canonical_config.parent().ok_or_else(|| {
        error(
            "trust.artifact_bundle",
            DeploymentErrorCode::InvalidValue,
            "configuration has no artifact base directory",
        )
    })?;
    let candidate = fs::canonicalize(base.join(reference)).map_err(|_| {
        error(
            "trust.artifact_bundle",
            DeploymentErrorCode::Io,
            "trusted artifact bundle cannot be read",
        )
    })?;
    if !candidate.starts_with(base) {
        return Err(error(
            "trust.artifact_bundle",
            DeploymentErrorCode::InvalidValue,
            "trusted artifact bundle escapes the configuration directory",
        ));
    }
    Ok(candidate)
}

fn read_bounded_file(
    path: &Path,
    maximum_bytes: usize,
    error_path: &str,
    read_message: &'static str,
    size_message: &'static str,
) -> Result<Vec<u8>, DeploymentError> {
    let metadata =
        fs::metadata(path).map_err(|_| error(error_path, DeploymentErrorCode::Io, read_message))?;
    if !metadata.is_file() || metadata.len() > maximum_bytes as u64 {
        return Err(error(
            error_path,
            if metadata.is_file() {
                DeploymentErrorCode::TooLarge
            } else {
                DeploymentErrorCode::Io
            },
            if metadata.is_file() {
                size_message
            } else {
                read_message
            },
        ));
    }
    let bytes =
        fs::read(path).map_err(|_| error(error_path, DeploymentErrorCode::Io, read_message))?;
    if bytes.len() > maximum_bytes {
        return Err(error(
            error_path,
            DeploymentErrorCode::TooLarge,
            size_message,
        ));
    }
    Ok(bytes)
}

fn map_registry_build_error(source: RegistryBuildError) -> DeploymentError {
    let path = match source {
        RegistryBuildError::DuplicateBinding(_)
        | RegistryBuildError::MissingDescriptor(_)
        | RegistryBuildError::UnreferencedDescriptor(_)
        | RegistryBuildError::HostingUnsupported(_)
        | RegistryBuildError::EffectDenied(_)
        | RegistryBuildError::DuplicateBoundImplementation(_) => "bindings",
        RegistryBuildError::DuplicatePreset(_)
        | RegistryBuildError::InvalidPreset(_)
        | RegistryBuildError::PresetHasNoCandidate(_) => "presets",
        _ => "trust.artifact_bundle",
    };
    error(
        path,
        DeploymentErrorCode::RegistryMismatch,
        "trusted capability artifacts and deployment policy are inconsistent",
    )
}

fn normalize_host(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 253 || value.contains(['/', ':', '@']) {
        return None;
    }
    let url = Url::parse(&format!("https://{value}")).ok()?;
    match url.host()? {
        Host::Domain(host) if host.eq_ignore_ascii_case(value) => Some(host.to_ascii_lowercase()),
        _ => None,
    }
}

fn normalize_origin(value: &str) -> Option<String> {
    if value.len() > 8192 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let loopback = match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        _ => false,
    };
    if !matches!(url.scheme(), "http" | "https")
        || (url.scheme() == "http" && !loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.port_or_known_default().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

fn error(path: &str, code: DeploymentErrorCode, message: &'static str) -> DeploymentError {
    DeploymentError {
        code,
        path: path.to_owned(),
        message,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::domain::StreamKind;
    use crate::ports::{PortErrorKind, PortKind};
    use crate::registry::{
        CapabilityKey, DefinitionProvenance, DescriptorCommon, EntailmentRule, HostingKind,
        PresentDescriptor, PresentGuaranteeBasis, PresentInputContract, ProducedGuarantees,
        RecordTrustProof, RenderDescriptor, ResolveDescriptor, SourceFactRequirements,
        SourceLifetimeRequirement, StableLifetimeClaim,
    };
    use axum::{routing::get, Json, Router};

    #[derive(Default)]
    struct TestEnvironment(BTreeMap<String, String>);

    static NEXT_TEST_DIRECTORY: AtomicU64 = AtomicU64::new(1);

    impl Environment for TestEnvironment {
        fn get(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    fn digest(character: char) -> String {
        format!("sha256:{}", character.to_string().repeat(64))
    }

    fn trusted_artifacts() -> (Vec<u8>, String, String) {
        fn definition(
            contract_id: &str,
            port: PortKind,
            permitted_effects: EffectSet,
            suite: &str,
        ) -> CapabilityDefinition {
            let mut definition = CapabilityDefinition {
                definition_digest: digest('0'),
                provenance: DefinitionProvenance::OperatorTrustStore,
                key: CapabilityKey {
                    contract_id: contract_id.into(),
                    major: 1,
                },
                port,
                input_schema_fingerprint: digest('1'),
                output_schema_fingerprint: digest('2'),
                requirements_schema_fingerprint: digest('3'),
                guarantees_schema_fingerprint: digest('4'),
                entailment_rule: EntailmentRule::PositiveRequirementsV1,
                permitted_effects,
                error_contract: BTreeSet::from([
                    PortErrorKind::InvalidInput,
                    PortErrorKind::Unavailable,
                    PortErrorKind::ContractViolation,
                ]),
                conformance_suite_id: suite.into(),
                conformance_suite_digest: digest('5'),
            };
            definition.seal_content_digest();
            definition
        }

        fn record_for(
            definition: &CapabilityDefinition,
            descriptor: &ImplementationDescriptor,
        ) -> ConformanceRecord {
            let common = descriptor.common();
            let mut record = ConformanceRecord {
                record_digest: digest('0'),
                descriptor_digest: descriptor.descriptor_digest(),
                implementation_id: common.implementation_id.clone(),
                revision: common.revision.clone(),
                artifact_digest: common.artifact_digest.clone(),
                capability: common.capability.clone(),
                definition_digest: common.definition_digest.clone(),
                port: descriptor.port(),
                input_schema_fingerprint: common.input_schema_fingerprint.clone(),
                output_schema_fingerprint: common.output_schema_fingerprint.clone(),
                requirements_schema_fingerprint: definition.requirements_schema_fingerprint.clone(),
                guarantees_schema_fingerprint: definition.guarantees_schema_fingerprint.clone(),
                entailment_rule: definition.entailment_rule,
                conformance_suite_id: definition.conformance_suite_id.clone(),
                conformance_suite_digest: definition.conformance_suite_digest.clone(),
                trust_proof: RecordTrustProof::Allowlisted,
            };
            record.seal_content_digest();
            record
        }

        fn bind_record(
            definition: &CapabilityDefinition,
            mut descriptor: ImplementationDescriptor,
        ) -> (ImplementationDescriptor, ConformanceRecord) {
            let record = record_for(definition, &descriptor);
            match &mut descriptor {
                ImplementationDescriptor::Resolve(value) => {
                    value.common.conformance_record_digest = record.record_digest.clone();
                }
                ImplementationDescriptor::Present(value) => {
                    value.common.conformance_record_digest = record.record_digest.clone();
                }
                ImplementationDescriptor::Render(value) => {
                    value.common.conformance_record_digest = record.record_digest.clone();
                }
            }
            (descriptor, record)
        }

        let resolver_definition = definition(
            "media.resolve.yt-dlp",
            PortKind::Resolve,
            EffectSet::from_effects([Effect::Network]),
            "yt-dlp.v1",
        );
        let presenter_definition = definition(
            "media.presentation.hls.vod",
            PortKind::Present,
            EffectSet::from_effects([Effect::Network, Effect::Secret]),
            "hls-vod.v1",
        );
        let renderer_definition = definition(
            "media.render.safe",
            PortKind::Render,
            EffectSet::none(),
            "safe-render.v1",
        );

        let resolver_descriptor = ImplementationDescriptor::Resolve(ResolveDescriptor {
            common: DescriptorCommon {
                implementation_id: "resolver.yt-dlp".into(),
                revision: "2.0.0".into(),
                artifact_digest: digest('b'),
                capability: resolver_definition.key.clone(),
                definition_digest: resolver_definition.definition_digest.clone(),
                input_schema_fingerprint: resolver_definition.input_schema_fingerprint.clone(),
                output_schema_fingerprint: resolver_definition.output_schema_fingerprint.clone(),
                required_effects: EffectSet::from_effects([Effect::Network]),
                hosting: HostingKind::Builtin,
                conformance_record_digest: digest('0'),
            },
            accepted_resource_schemes: BTreeSet::from(["http".into(), "https".into()]),
            produced_evidence_methods: BTreeSet::from([
                crate::domain::EvidenceMethod::WrapperContract,
            ]),
        });
        let presenter_descriptor = ImplementationDescriptor::Present(PresentDescriptor {
            common: DescriptorCommon {
                implementation_id: "presenter.hls".into(),
                revision: "2.0.0".into(),
                artifact_digest: digest('a'),
                capability: presenter_definition.key.clone(),
                definition_digest: presenter_definition.definition_digest.clone(),
                input_schema_fingerprint: presenter_definition.input_schema_fingerprint.clone(),
                output_schema_fingerprint: presenter_definition.output_schema_fingerprint.clone(),
                required_effects: EffectSet::from_effects([Effect::Network, Effect::Secret]),
                hosting: HostingKind::Rpc,
                conformance_record_digest: digest('0'),
            },
            input_contract: PresentInputContract {
                minimum_representations: 1,
                maximum_representations: 16,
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
                stable_lifetime: StableLifetimeClaim::AtLeastSeconds(7_200),
            }),
        });
        let renderer_descriptor = ImplementationDescriptor::Render(RenderDescriptor {
            common: DescriptorCommon {
                implementation_id: "renderer.safe".into(),
                revision: "2.0.0".into(),
                artifact_digest: digest('c'),
                capability: renderer_definition.key.clone(),
                definition_digest: renderer_definition.definition_digest.clone(),
                input_schema_fingerprint: renderer_definition.input_schema_fingerprint.clone(),
                output_schema_fingerprint: renderer_definition.output_schema_fingerprint.clone(),
                required_effects: EffectSet::none(),
                hosting: HostingKind::Builtin,
                conformance_record_digest: digest('0'),
            },
            accepted_media_types: BTreeSet::from(["application/vnd.apple.mpegurl".into()]),
            delivery_kinds: BTreeSet::from([
                crate::domain::DeliveryRequirements::MetadataJson,
                crate::domain::DeliveryRequirements::TemporaryRedirect,
            ]),
        });

        let (resolver_descriptor, resolver_record) =
            bind_record(&resolver_definition, resolver_descriptor);
        let (presenter_descriptor, presenter_record) =
            bind_record(&presenter_definition, presenter_descriptor);
        let (renderer_descriptor, renderer_record) =
            bind_record(&renderer_definition, renderer_descriptor);
        let definitions = vec![
            resolver_definition,
            presenter_definition,
            renderer_definition,
        ];
        let records = vec![presenter_record, resolver_record, renderer_record];
        let definition_digests = definitions
            .iter()
            .map(|definition| format!("\"{}\"", definition.definition_digest))
            .collect::<Vec<_>>()
            .join(", ");
        let record_digests = records
            .iter()
            .map(|record| format!("\"{}\"", record.record_digest))
            .collect::<Vec<_>>()
            .join(", ");
        let bytes = serde_json::to_vec(&TrustedArtifactBundle {
            version: TRUST_ARTIFACT_BUNDLE_VERSION.into(),
            definitions,
            descriptors: vec![
                presenter_descriptor,
                resolver_descriptor,
                renderer_descriptor,
            ],
            conformance_records: records,
        })
        .expect("serialize trusted artifacts");
        (bytes, definition_digests, record_digests)
    }

    fn config(secret_ref: &str, definition_digest: &str, record_digest: &str) -> String {
        format!(
            r#"version: "2"
trust:
  artifact_bundle: "trusted-capabilities.json"
  definition_digests: [{}]
  conformance_record_digests: [{}]
policies:
  allowed_playback_origins: ["https://media.example"]
bindings:
  - implementation_id: "resolver.yt-dlp"
    revision: "2.0.0"
    hosting:
      kind: builtin
      entrypoint: "resolver.yt-dlp-http.v1"
      config:
        wrapper_origin: "https://wrapper.example"
        action_path: "/api/execute"
        allowed_resource_hosts: ["youtube.com", "www.youtube.com"]
        allowed_source_origins: ["https://media.example"]
        allowed_source_host_suffixes: ["googlevideo.com"]
        allowed_source_headers: ["Cookie", "User-Agent"]
        maximum_response_bytes: 2097152
    effects: [network]
  - implementation_id: "presenter.hls"
    revision: "2.0.0"
    hosting: {{ kind: rpc, endpoint_origin: "https://presenter.example" }}
    secret_ref: "{}"
    effects: [network, secret]
  - implementation_id: "renderer.safe"
    revision: "2.0.0"
    hosting: {{ kind: builtin, entrypoint: "renderer.safe.v1" }}
    effects: []
presets:
  - name: "media-server"
    ordered_implementations: ["presenter.hls"]
    requirements:
      accepted_media_types: ["application/vnd.apple.mpegurl"]
      finite: required
      random_access: required
      reconnect: required
      minimum_lifetime_seconds: 3600
default_play_preset: "media-server"
"#,
            definition_digest, record_digest, secret_ref
        )
    }

    fn valid_inputs(secret_ref: &str) -> (String, Vec<u8>) {
        let (artifacts, definition_digest, record_digest) = trusted_artifacts();
        (
            config(secret_ref, &definition_digest, &record_digest),
            artifacts,
        )
    }

    fn test_directory() -> PathBuf {
        PathBuf::from("./tmp").join(format!(
            "deployment-test-{}-{}",
            std::process::id(),
            NEXT_TEST_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ))
    }

    async fn spawn_handshake_server(handshake: serde_json::Value) -> String {
        spawn_counted_handshake_server(handshake).await.0
    }

    async fn spawn_counted_handshake_server(
        handshake: serde_json::Value,
    ) -> (String, Arc<AtomicU64>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind handshake server");
        let address = listener.local_addr().expect("handshake server address");
        let calls = Arc::new(AtomicU64::new(0));
        let route_calls = calls.clone();
        let app = Router::new().route(
            "/v2/present/handshake",
            get(move || {
                let handshake = handshake.clone();
                let calls = route_calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::Relaxed);
                    Json(handshake)
                }
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{address}"), calls)
    }

    #[test]
    fn resolves_only_explicit_env_references_and_redacts_values() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "sentinel-secret".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let deployment = parse_deployment(config.as_bytes(), &artifacts, &environment)
            .expect("valid deployment");
        assert_eq!(deployment.limits, OperationalLimits::default());
        assert_eq!(
            deployment.presets["media-server"]
                .requirements
                .minimum_lifetime_seconds,
            3_600
        );
        assert!(!format!("{deployment:?}").contains("sentinel-secret"));
        assert!(!format!("{:?}", deployment.secrets).contains("sentinel-secret"));
        let descriptor = DescriptorKey {
            implementation_id: "presenter.hls".into(),
            revision: "2.0.0".into(),
        };
        assert!(deployment.registry().descriptor(&descriptor).is_some());
        assert_eq!(
            deployment
                .registry()
                .binding(&descriptor)
                .map(|value| &value.hosting),
            Some(&HostingBinding::Rpc {
                endpoint_origin: "https://presenter.example".into(),
                secret_ref: Some("env://PRESENTER_TOKEN".into()),
            })
        );
        let Some(BuiltinRuntimeConfig::YtDlpHttp(resolver)) = deployment
            .bindings
            .get("resolver.yt-dlp")
            .and_then(|binding| binding.builtin_config.as_ref())
        else {
            panic!("typed resolver runtime config must be attached to its binding");
        };
        assert_eq!(resolver.wrapper_origin, "https://wrapper.example");
        assert_eq!(resolver.action_path, "/api/execute");
        assert_eq!(
            resolver.allowed_source_headers,
            BTreeSet::from(["cookie".into(), "user-agent".into()])
        );
    }

    #[test]
    fn resolver_policy_is_binding_owned_and_changes_the_effective_generation() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let deployment = parse_deployment(config.as_bytes(), &artifacts, &environment)
            .expect("valid deployment");
        let changed = config.replace("/api/execute", "/api/execute-v2");
        let changed = parse_deployment(changed.as_bytes(), &artifacts, &environment)
            .expect("valid changed deployment");
        assert_ne!(
            deployment.registry().generation(),
            changed.registry().generation(),
            "entrypoint-owned runtime policy must be pinned by the generation"
        );

        let legacy = config.replace(
            "policies:\n",
            "policies:\n  allowed_resource_hosts: [\"youtube.com\"]\n",
        );
        assert_eq!(
            parse_deployment(legacy.as_bytes(), &artifacts, &environment)
                .expect_err("global resource policy is a removed config shape")
                .code,
            DeploymentErrorCode::Syntax
        );

        let mut missing: serde_yaml::Value =
            serde_yaml::from_str(&config).expect("parse deployment fixture");
        missing["bindings"][0]["hosting"]
            .as_mapping_mut()
            .expect("resolver hosting mapping")
            .remove(serde_yaml::Value::String("config".into()));
        let missing = serde_yaml::to_string(&missing).expect("serialize deployment fixture");
        let error = parse_deployment(missing.as_bytes(), &artifacts, &environment)
            .expect_err("yt-dlp builtin requires its closed runtime config");
        assert_eq!(error.code, DeploymentErrorCode::RegistryMismatch);
        assert_eq!(error.path, "bindings.resolver.yt-dlp");
    }

    #[test]
    fn rejects_inline_or_missing_secrets_and_unknown_fields() {
        let environment = TestEnvironment::default();
        let (inline_config, artifacts) = valid_inputs("literal-secret");
        assert_eq!(
            parse_deployment(inline_config.as_bytes(), &artifacts, &environment)
                .expect_err("inline secret must fail")
                .code,
            DeploymentErrorCode::InvalidValue
        );
        let (missing_config, artifacts) = valid_inputs("env://MISSING");
        assert_eq!(
            parse_deployment(missing_config.as_bytes(), &artifacts, &environment)
                .expect_err("missing secret must fail")
                .code,
            DeploymentErrorCode::MissingSecret
        );
        let unknown =
            missing_config.replace("version: \"2\"", "version: \"2\"\nlegacy_provider: true");
        assert_eq!(
            parse_deployment(unknown.as_bytes(), &artifacts, &environment)
                .expect_err("unknown field must fail")
                .code,
            DeploymentErrorCode::Syntax
        );
        let (config, artifacts) = valid_inputs("env://MISSING");
        let forged_binding_claim = config.replace(
            "    revision: \"2.0.0\"",
            &format!(
                "    revision: \"2.0.0\"\n    artifact_digest: \"{}\"",
                digest('a')
            ),
        );
        assert_eq!(
            parse_deployment(forged_binding_claim.as_bytes(), &artifacts, &environment)
                .expect_err("binding capability claims must be rejected")
                .code,
            DeploymentErrorCode::Syntax
        );
    }

    #[test]
    fn rejects_out_of_range_and_insecure_non_loopback_origins() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let bad_limit = config.replace("trust:", "limits:\n  total_deadline_ms: 99\ntrust:");
        assert_eq!(
            parse_deployment(bad_limit.as_bytes(), &artifacts, &environment)
                .expect_err("bound")
                .path,
            "limits"
        );
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let insecure = config.replace("https://presenter.example", "http://presenter.example");
        assert_eq!(
            parse_deployment(insecure.as_bytes(), &artifacts, &environment)
                .expect_err("origin")
                .code,
            DeploymentErrorCode::InvalidValue
        );
    }

    #[test]
    fn rejects_untrusted_or_binding_manufactured_capability_claims() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");

        let wrong_revision = config.replace("revision: \"2.0.0\"", "revision: \"2.0.1\"");
        let error = parse_deployment(wrong_revision.as_bytes(), &artifacts, &environment)
            .expect_err("binding cannot create an unknown descriptor revision");
        assert_eq!(error.code, DeploymentErrorCode::RegistryMismatch);
        assert_eq!(error.path, "bindings");

        let mut bundle: TrustedArtifactBundle =
            serde_json::from_slice(&artifacts).expect("fixture bundle");
        bundle.definitions[0].conformance_suite_id = "self-asserted-suite".into();
        let tampered = serde_json::to_vec(&bundle).expect("tampered bundle");
        let error = parse_deployment(config.as_bytes(), &tampered, &environment)
            .expect_err("artifact content cannot outgrow its trusted digest");
        assert_eq!(error.code, DeploymentErrorCode::RegistryMismatch);
        assert_eq!(error.path, "trust.artifact_bundle");

        let mut bundle: TrustedArtifactBundle =
            serde_json::from_slice(&artifacts).expect("fixture bundle");
        bundle.definitions[0].provenance = DefinitionProvenance::CoreRelease;
        let forged_provenance = serde_json::to_vec(&bundle).expect("forged provenance bundle");
        let error = parse_deployment(config.as_bytes(), &forged_provenance, &environment)
            .expect_err("external artifacts cannot claim core-release provenance");
        assert_eq!(error.code, DeploymentErrorCode::InvalidValue);
        assert_eq!(error.path, "trust.artifact_bundle");
    }

    #[test]
    fn rejects_missing_malformed_and_escaping_artifact_references() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let escaping = config.replace("trusted-capabilities.json", "../trusted-capabilities.json");
        assert_eq!(
            parse_deployment(escaping.as_bytes(), &artifacts, &environment)
                .expect_err("artifact path escape")
                .path,
            "trust.artifact_bundle"
        );
        assert_eq!(
            parse_deployment(config.as_bytes(), b"{}", &environment)
                .expect_err("missing artifact fields")
                .code,
            DeploymentErrorCode::Syntax
        );
    }

    #[test]
    fn file_loader_resolves_the_bounded_bundle_relative_to_config() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let directory = test_directory();
        fs::create_dir_all(&directory).expect("create repository-local test directory");
        let config_path = directory.join("deployment.yaml");
        let artifact_path = directory.join("trusted-capabilities.json");
        fs::write(&config_path, config).expect("write deployment fixture");
        fs::write(&artifact_path, artifacts).expect("write artifact fixture");

        let deployment = load_deployment(&config_path, &environment).expect("load deployment");
        assert!(deployment.registry().preset("media-server").is_some());

        fs::remove_dir_all(&directory).expect("remove repository-local test directory");
    }

    #[tokio::test]
    async fn ready_state_requires_a_real_exact_handshake() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let bundle: TrustedArtifactBundle =
            serde_json::from_slice(&artifacts).expect("fixture bundle");
        let record_digest = bundle.conformance_records[0].record_digest.clone();
        let handshake = serde_json::json!({
            "protocol": crate::rpc_presenter::PRESENT_RPC_PROTOCOL,
            "port": crate::rpc_presenter::PRESENT_PORT,
            "schema_fingerprint": crate::rpc_presenter::PRESENT_RPC_SCHEMA_FINGERPRINT,
            "implementation_id": "presenter.hls",
            "implementation_revision": "2.0.0",
            "artifact_digest": digest('a'),
            "conformance_record_digest": record_digest,
        });
        let origin = spawn_handshake_server(handshake).await;
        let config = config.replace("https://presenter.example", &origin);
        let deployment = Arc::new(
            parse_deployment(config.as_bytes(), &artifacts, &environment)
                .expect("valid deployment"),
        );
        let ready = Arc::new(
            deployment
                .validate_startup()
                .await
                .expect("exact handshake creates ready state"),
        );
        let descriptor = DescriptorKey {
            implementation_id: "presenter.hls".into(),
            revision: "2.0.0".into(),
        };
        assert!(ready.rpc_presenter(&descriptor).is_some());
        assert_eq!(
            ready.registry().generation(),
            ready.deployment().registry().generation()
        );
        let health = HealthState::default();
        assert_eq!(health.ready(), Readiness::NotReady);
        health.install(ready.clone());
        assert_eq!(health.ready(), Readiness::Ready);
        health.clear();
        assert_eq!(health.ready(), Readiness::NotReady);

        let service = crate::runtime::ProductionApiService::from_ready((*ready).clone())
            .expect("ready deployment composes the production v2 runtime");
        assert_eq!(
            crate::routes::ApiService::readiness(service.as_ref()),
            Readiness::Ready
        );
        let resolver = DescriptorKey {
            implementation_id: "resolver.yt-dlp".into(),
            revision: "2.0.0".into(),
        };
        ready
            .availability()
            .mark_unavailable(&resolver)
            .expect("resolver is part of the ready snapshot");
        assert_eq!(
            crate::routes::ApiService::readiness(service.as_ref()),
            Readiness::NotReady
        );
        ready
            .availability()
            .mark_available(&resolver)
            .expect("resolver can recover in the same snapshot");
        let renderer = DescriptorKey {
            implementation_id: "renderer.safe".into(),
            revision: "2.0.0".into(),
        };
        ready
            .availability()
            .mark_unavailable(&renderer)
            .expect("renderer is part of the ready snapshot");
        assert_eq!(
            crate::routes::ApiService::readiness(service.as_ref()),
            Readiness::NotReady
        );
    }

    #[tokio::test]
    async fn handshake_mismatch_cannot_create_ready_state() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (config, artifacts) = valid_inputs("env://PRESENTER_TOKEN");
        let bundle: TrustedArtifactBundle =
            serde_json::from_slice(&artifacts).expect("fixture bundle");
        let handshake = serde_json::json!({
            "protocol": crate::rpc_presenter::PRESENT_RPC_PROTOCOL,
            "port": crate::rpc_presenter::PRESENT_PORT,
            "schema_fingerprint": crate::rpc_presenter::PRESENT_RPC_SCHEMA_FINGERPRINT,
            "implementation_id": "presenter.hls",
            "implementation_revision": "2.0.0",
            "artifact_digest": digest('f'),
            "conformance_record_digest": bundle.conformance_records[0].record_digest,
        });
        let origin = spawn_handshake_server(handshake).await;
        let config = config.replace("https://presenter.example", &origin);
        let deployment = Arc::new(
            parse_deployment(config.as_bytes(), &artifacts, &environment)
                .expect("valid deployment"),
        );
        let error = deployment
            .validate_startup()
            .await
            .expect_err("mismatched handshake must not create ready state");
        assert_eq!(error.code, DeploymentErrorCode::HandshakeMismatch);
        assert_eq!(error.path, "bindings.presenter.hls");
    }

    #[tokio::test]
    async fn invalid_builtin_present_descriptor_is_rejected_before_any_rpc_handshake() {
        let environment = TestEnvironment(BTreeMap::from([(
            "PRESENTER_TOKEN".to_owned(),
            "x".to_owned(),
        )]));
        let (artifacts, _, _) = trusted_artifacts();
        let mut bundle: TrustedArtifactBundle =
            serde_json::from_slice(&artifacts).expect("fixture bundle");

        let mut direct_descriptor = bundle
            .descriptors
            .iter()
            .find_map(|descriptor| match descriptor {
                ImplementationDescriptor::Present(value) => Some(value.clone()),
                _ => None,
            })
            .expect("fixture presenter descriptor");
        direct_descriptor.common.implementation_id = "presenter.direct".into();
        direct_descriptor.common.artifact_digest = digest('d');
        direct_descriptor.common.hosting = HostingKind::Builtin;
        direct_descriptor.common.required_effects = EffectSet::none();
        let direct_descriptor = ImplementationDescriptor::Present(direct_descriptor);

        let mut direct_record = bundle
            .conformance_records
            .iter()
            .find(|record| record.implementation_id == "presenter.hls")
            .cloned()
            .expect("fixture presenter record");
        direct_record.record_digest = digest('0');
        direct_record.descriptor_digest = direct_descriptor.descriptor_digest();
        direct_record.implementation_id = "presenter.direct".into();
        direct_record.artifact_digest = digest('d');
        direct_record.seal_content_digest();
        let mut direct_descriptor = direct_descriptor;
        let ImplementationDescriptor::Present(value) = &mut direct_descriptor else {
            unreachable!("constructed as Present")
        };
        value.common.conformance_record_digest = direct_record.record_digest.clone();
        bundle.descriptors.push(direct_descriptor);
        bundle.conformance_records.push(direct_record);

        let definition_digests = bundle
            .definitions
            .iter()
            .map(|definition| format!("\"{}\"", definition.definition_digest))
            .collect::<Vec<_>>()
            .join(", ");
        let record_digests = bundle
            .conformance_records
            .iter()
            .map(|record| format!("\"{}\"", record.record_digest))
            .collect::<Vec<_>>()
            .join(", ");
        let artifacts = serde_json::to_vec(&bundle).expect("serialize extended artifact bundle");

        let rpc_record = bundle
            .conformance_records
            .iter()
            .find(|record| record.implementation_id == "presenter.hls")
            .expect("RPC presenter record");
        let handshake = serde_json::json!({
            "protocol": crate::rpc_presenter::PRESENT_RPC_PROTOCOL,
            "port": crate::rpc_presenter::PRESENT_PORT,
            "schema_fingerprint": crate::rpc_presenter::PRESENT_RPC_SCHEMA_FINGERPRINT,
            "implementation_id": "presenter.hls",
            "implementation_revision": "2.0.0",
            "artifact_digest": digest('a'),
            "conformance_record_digest": rpc_record.record_digest,
        });
        let (origin, handshake_calls) = spawn_counted_handshake_server(handshake).await;
        let config = config(
            "env://PRESENTER_TOKEN",
            &definition_digests,
            &record_digests,
        )
        .replace("https://presenter.example", &origin)
        .replace(
            "  - implementation_id: \"renderer.safe\"",
            r#"  - implementation_id: "presenter.direct"
    revision: "2.0.0"
    hosting: { kind: builtin, entrypoint: "presenter.direct.v1" }
    effects: []
  - implementation_id: "renderer.safe""#,
        );

        let error = match parse_deployment(config.as_bytes(), &artifacts, &environment) {
            Ok(deployment) => Arc::new(deployment)
                .validate_startup()
                .await
                .expect_err("invalid direct descriptor must not create a ready deployment"),
            Err(error) => error,
        };
        assert_eq!(error.code, DeploymentErrorCode::RegistryMismatch);
        assert_eq!(error.path, "bindings.presenter.direct");
        assert_eq!(
            handshake_calls.load(Ordering::Relaxed),
            0,
            "all builtin bindings must be validated before the first RPC handshake"
        );
    }
}
