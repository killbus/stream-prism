use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use url::{Host, Url};

pub const MAX_URL_BYTES: usize = 8192;
pub const MAX_REPRESENTATIONS: usize = 16;
pub const MAX_STREAMS_PER_REPRESENTATION: usize = 16;
pub const MAX_MINIMUM_LIFETIME_SECONDS: u64 = 604_800;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DomainError {
    InvalidResourceUrl,
    InvalidMediaType,
    InvalidIdentifier,
    InvalidDigest,
    InvalidRepresentationCount,
    DuplicateRepresentationId,
    InvalidStreamCount,
    DuplicateAcceptedMediaType,
    MinimumLifetimeOutOfRange,
    PresentationLifetimeMismatch,
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidResourceUrl => "resource URL is invalid",
            Self::InvalidMediaType => "media type is invalid",
            Self::InvalidIdentifier => "identifier is invalid",
            Self::InvalidDigest => "digest is invalid",
            Self::InvalidRepresentationCount => "representation count is invalid",
            Self::DuplicateRepresentationId => "representation IDs must be unique",
            Self::InvalidStreamCount => "stream count is invalid",
            Self::DuplicateAcceptedMediaType => "accepted media types must be unique",
            Self::MinimumLifetimeOutOfRange => "minimum lifetime is out of range",
            Self::PresentationLifetimeMismatch => {
                "presentation expiry and stable lifetime do not agree"
            }
        })
    }
}

impl std::error::Error for DomainError {}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ResourceRef {
    url: Url,
}

impl fmt::Debug for ResourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResourceRef(<redacted>)")
    }
}

impl ResourceRef {
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        if value.len() > MAX_URL_BYTES || !has_valid_percent_encoding(value) {
            return Err(DomainError::InvalidResourceUrl);
        }
        let url = Url::parse(value).map_err(|_| DomainError::InvalidResourceUrl)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || !matches!(url.host(), Some(Host::Domain(_)))
            || url.port_or_known_default().is_none()
        {
            return Err(DomainError::InvalidResourceUrl);
        }
        Ok(Self { url })
    }

    pub fn as_url(&self) -> &Url {
        &self.url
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    Audio,
    Video,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaStream {
    pub kind: StreamKind,
    pub codec: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum DurationState {
    Unknown,
    Finite,
    Open,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum SupportState {
    Unknown,
    Supported,
    Unsupported,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceStableLifetime {
    Unknown,
    Until(DateTime<Utc>),
    Unbounded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceCapabilities {
    pub duration: DurationState,
    pub random_access: SupportState,
    pub reconnect: SupportState,
    pub direct_delivery: SupportState,
    pub stable_lifetime: SourceStableLifetime,
}

impl SourceCapabilities {
    pub fn requirement_failures(
        &self,
        requirements: &PresentationRequirements,
        media_type: Option<&str>,
        now: DateTime<Utc>,
    ) -> Vec<RequirementFailure> {
        let mut failures = Vec::new();
        if !media_type.is_some_and(|value| requirements.accepts_media_type(value)) {
            failures.push(RequirementFailure::MediaType);
        }
        if requirements.finite == RequirementLevel::Required
            && self.duration != DurationState::Finite
        {
            failures.push(RequirementFailure::Finite);
        }
        if requirements.random_access == RequirementLevel::Required
            && self.random_access != SupportState::Supported
        {
            failures.push(RequirementFailure::RandomAccess);
        }
        if requirements.reconnect == RequirementLevel::Required
            && self.reconnect != SupportState::Supported
        {
            failures.push(RequirementFailure::Reconnect);
        }
        if !source_lifetime_entails(
            &self.stable_lifetime,
            requirements.minimum_lifetime_seconds,
            now,
        ) {
            failures.push(RequirementFailure::Lifetime);
        }
        failures
    }
}

fn source_lifetime_entails(
    lifetime: &SourceStableLifetime,
    minimum_seconds: u64,
    now: DateTime<Utc>,
) -> bool {
    match lifetime {
        SourceStableLifetime::Unknown => false,
        SourceStableLifetime::Unbounded => true,
        SourceStableLifetime::Until(until) => remaining_seconds(*until, now) >= minimum_seconds,
    }
}

fn remaining_seconds(until: DateTime<Utc>, now: DateTime<Utc>) -> u64 {
    (until - now).num_seconds().max(0) as u64
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceMethod {
    TrustedFixture,
    WrapperContract,
    Probe,
    SignedMetadata,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilityEvidence {
    pub issuer_implementation_id: String,
    pub issuer_revision: String,
    pub method: EvidenceMethod,
    pub digest: String,
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub struct SourceLease {
    vault_id: u64,
    slot: u64,
}

impl fmt::Debug for SourceLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SourceLease(<opaque>)")
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub struct PresentationLease {
    vault_id: u64,
    slot: u64,
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(crate) struct RequestVaultScope(u64);

impl fmt::Debug for RequestVaultScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RequestVaultScope(<opaque>)")
    }
}

impl fmt::Debug for PresentationLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PresentationLease(<opaque>)")
    }
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct SourceLeaseMaterial {
    pub(crate) url: Url,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) auth_scope_digest: String,
    pub(crate) source_origin: String,
    pub(crate) allowed_effects: EffectSet,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct DirectSourceMaterial {
    pub(crate) url: Url,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for DirectSourceMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectSourceMaterial")
            .field("url", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl fmt::Debug for SourceLeaseMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceLeaseMaterial")
            .field("url", &"<redacted>")
            .field("headers", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("auth_scope_digest", &self.auth_scope_digest)
            .field("source_origin", &"<redacted>")
            .field("allowed_effects", &self.allowed_effects)
            .finish()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceAccessFacts {
    headerless: bool,
}

impl SourceAccessFacts {
    pub fn is_headerless(&self) -> bool {
        self.headerless
    }
}

// Issuance is consumed by the disconnected resolver/materializer slices in C3/C4.
pub(crate) struct IssuedSourceLease {
    pub(crate) locator: SourceLease,
    pub(crate) access: SourceAccessFacts,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct PresentationLeaseMaterial {
    pub(crate) url: Url,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

impl fmt::Debug for PresentationLeaseMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresentationLeaseMaterial")
            .field("url", &"<redacted>")
            .field("headers", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct RequestVault {
    inner: Arc<Mutex<RequestVaultInner>>,
}

// The request context owns this vault for the lifetime of one logical request.
// These crate-private accessors are the only source/presentation issuance path.
struct RequestVaultInner {
    id: u64,
    next_slot: u64,
    sources: HashMap<u64, SourceLeaseMaterial>,
    presentations: HashMap<u64, PresentationLeaseMaterial>,
}

impl fmt::Debug for RequestVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock_inner();
        f.debug_struct("RequestVault")
            .field("source_count", &inner.sources.len())
            .field("presentation_count", &inner.presentations.len())
            .finish_non_exhaustive()
    }
}

impl Default for RequestVault {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestVault {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RequestVaultInner {
                id: NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed),
                next_slot: 1,
                sources: HashMap::new(),
                presentations: HashMap::new(),
            })),
        }
    }

    pub(crate) fn issue_source(&self, material: SourceLeaseMaterial) -> IssuedSourceLease {
        let mut inner = self.lock_inner();
        let slot = Self::issue_slot(&mut inner);
        let access = SourceAccessFacts {
            headerless: material.headers.is_empty(),
        };
        inner.sources.insert(slot, material);
        IssuedSourceLease {
            locator: SourceLease {
                vault_id: inner.id,
                slot,
            },
            access,
        }
    }

    pub(crate) fn issue_presentation(
        &self,
        material: PresentationLeaseMaterial,
    ) -> PresentationLease {
        let mut inner = self.lock_inner();
        let slot = Self::issue_slot(&mut inner);
        inner.presentations.insert(slot, material);
        PresentationLease {
            vault_id: inner.id,
            slot,
        }
    }

    pub(crate) fn scope(&self) -> RequestVaultScope {
        RequestVaultScope(self.lock_inner().id)
    }

    pub(crate) fn owns_source(&self, lease: &SourceLease) -> bool {
        let inner = self.lock_inner();
        lease.vault_id == inner.id && inner.sources.contains_key(&lease.slot)
    }

    // Source material may only leave the vault through the grant-bound
    // LeaseMaterializer. Keeping this primitive here lets the vault enforce
    // handle ownership without exposing source material to Present adapters.
    pub(crate) fn materialize_source(
        &self,
        scope: RequestVaultScope,
        lease: &SourceLease,
    ) -> Option<SourceLeaseMaterial> {
        let inner = self.lock_inner();
        (scope.0 == inner.id && lease.vault_id == inner.id)
            .then(|| inner.sources.get(&lease.slot).cloned())
            .flatten()
    }

    pub(crate) fn presentation(
        &self,
        lease: &PresentationLease,
    ) -> Option<PresentationLeaseMaterial> {
        let inner = self.lock_inner();
        (lease.vault_id == inner.id)
            .then(|| inner.presentations.get(&lease.slot).cloned())
            .flatten()
    }

    fn issue_slot(inner: &mut RequestVaultInner) -> u64 {
        let slot = inner.next_slot;
        inner.next_slot = inner.next_slot.saturating_add(1);
        slot
    }

    fn lock_inner(&self) -> MutexGuard<'_, RequestVaultInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceRepresentation {
    pub id: String,
    pub locator: SourceLease,
    pub access: SourceAccessFacts,
    pub media_type: Option<String>,
    pub streams: Vec<MediaStream>,
    pub capabilities: SourceCapabilities,
    pub evidence: CapabilityEvidence,
}

impl SourceRepresentation {
    fn validate(&self) -> Result<(), DomainError> {
        validate_opaque_identifier(&self.id)?;
        if !(1..=MAX_STREAMS_PER_REPRESENTATION).contains(&self.streams.len()) {
            return Err(DomainError::InvalidStreamCount);
        }
        if self
            .streams
            .iter()
            .filter_map(|stream| stream.codec.as_deref())
            .any(|codec| codec.is_empty() || codec.len() > 128)
        {
            return Err(DomainError::InvalidIdentifier);
        }
        if let Some(media_type) = &self.media_type {
            validate_media_type(media_type)?;
        }
        validate_trusted_identifier(&self.evidence.issuer_implementation_id)?;
        validate_revision(&self.evidence.issuer_revision)?;
        validate_sha256_digest(&self.evidence.digest)?;
        Ok(())
    }

    pub fn stream_kinds(&self) -> BTreeSet<StreamKind> {
        self.streams.iter().map(|stream| stream.kind).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MediaAsset {
    pub asset_id: String,
    pub revision: Option<String>,
    pub auth_scope_digest: String,
    pub representations: Vec<SourceRepresentation>,
}

impl MediaAsset {
    pub fn new(
        asset_id: String,
        revision: Option<String>,
        auth_scope_digest: String,
        representations: Vec<SourceRepresentation>,
    ) -> Result<Self, DomainError> {
        validate_opaque_identifier(&asset_id)?;
        if let Some(revision) = &revision {
            validate_sha256_digest(revision)?;
        }
        validate_sha256_digest(&auth_scope_digest)?;
        if !(1..=MAX_REPRESENTATIONS).contains(&representations.len()) {
            return Err(DomainError::InvalidRepresentationCount);
        }
        let mut ids = BTreeSet::new();
        for representation in &representations {
            representation.validate()?;
            if !ids.insert(&representation.id) {
                return Err(DomainError::DuplicateRepresentationId);
            }
        }
        Ok(Self {
            asset_id,
            revision,
            auth_scope_digest,
            representations,
        })
    }

    pub fn stream_kinds(&self) -> BTreeSet<StreamKind> {
        self.representations
            .iter()
            .flat_map(|representation| representation.stream_kinds())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementLevel {
    Any,
    Required,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationRequirements {
    pub accepted_media_types: Vec<String>,
    pub finite: RequirementLevel,
    pub random_access: RequirementLevel,
    pub reconnect: RequirementLevel,
    pub minimum_lifetime_seconds: u64,
}

impl PresentationRequirements {
    pub fn new(
        accepted_media_types: Vec<String>,
        finite: RequirementLevel,
        random_access: RequirementLevel,
        reconnect: RequirementLevel,
        minimum_lifetime_seconds: u64,
    ) -> Result<Self, DomainError> {
        if accepted_media_types.is_empty() || accepted_media_types.len() > 16 {
            return Err(DomainError::InvalidMediaType);
        }
        if minimum_lifetime_seconds > MAX_MINIMUM_LIFETIME_SECONDS {
            return Err(DomainError::MinimumLifetimeOutOfRange);
        }
        let normalized = accepted_media_types
            .into_iter()
            .map(|value| normalize_media_type(&value))
            .collect::<Result<Vec<_>, _>>()?;
        let unique = normalized.iter().collect::<BTreeSet<_>>();
        if unique.len() != normalized.len() {
            return Err(DomainError::DuplicateAcceptedMediaType);
        }
        Ok(Self {
            accepted_media_types: normalized,
            finite,
            random_access,
            reconnect,
            minimum_lifetime_seconds,
        })
    }

    pub fn accepts_media_type(&self, media_type: &str) -> bool {
        normalize_media_type(media_type)
            .is_ok_and(|value| self.accepted_media_types.contains(&value))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PresentationStableLifetime {
    Until(DateTime<Utc>),
    Unbounded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PresentationGuarantees {
    pub finite: bool,
    pub random_access: bool,
    pub reconnect: bool,
    pub stable_lifetime: PresentationStableLifetime,
}

impl PresentationGuarantees {
    pub fn requirement_failures(
        &self,
        requirements: &PresentationRequirements,
        media_type: &str,
        now: DateTime<Utc>,
    ) -> Vec<RequirementFailure> {
        let mut failures = Vec::new();
        if !requirements.accepts_media_type(media_type) {
            failures.push(RequirementFailure::MediaType);
        }
        if requirements.finite == RequirementLevel::Required && !self.finite {
            failures.push(RequirementFailure::Finite);
        }
        if requirements.random_access == RequirementLevel::Required && !self.random_access {
            failures.push(RequirementFailure::RandomAccess);
        }
        if requirements.reconnect == RequirementLevel::Required && !self.reconnect {
            failures.push(RequirementFailure::Reconnect);
        }
        let lifetime_satisfies = match self.stable_lifetime {
            PresentationStableLifetime::Unbounded => true,
            PresentationStableLifetime::Until(until) => {
                remaining_seconds(until, now) >= requirements.minimum_lifetime_seconds
            }
        };
        if !lifetime_satisfies {
            failures.push(RequirementFailure::Lifetime);
        }
        failures
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum RequirementFailure {
    MediaType,
    Finite,
    RandomAccess,
    Reconnect,
    Lifetime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PresentationRef {
    pub locator: PresentationLease,
    pub media_type: String,
    pub guarantees: PresentationGuarantees,
    pub expires_at: Option<DateTime<Utc>>,
}

impl PresentationRef {
    pub fn new(
        locator: PresentationLease,
        media_type: String,
        guarantees: PresentationGuarantees,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<Self, DomainError> {
        let media_type = normalize_media_type(&media_type)?;
        let agrees = match (&guarantees.stable_lifetime, expires_at) {
            (PresentationStableLifetime::Unbounded, None) => true,
            (PresentationStableLifetime::Until(until), Some(expires_at)) => *until == expires_at,
            _ => false,
        };
        if !agrees {
            return Err(DomainError::PresentationLifetimeMismatch);
        }
        Ok(Self {
            locator,
            media_type,
            guarantees,
            expires_at,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryRequirements {
    MetadataJson,
    TemporaryRedirect,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicPresentation {
    pub url: String,
    pub media_type: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub guarantees: PresentationGuarantees,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Delivery {
    MetadataJson(PublicPresentation),
    TemporaryRedirect {
        url: String,
        status: u16,
        cache_control: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Network,
    Compute,
    Storage,
    Secret,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct EffectSet(BTreeSet<Effect>);

impl EffectSet {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn from_effects(effects: impl IntoIterator<Item = Effect>) -> Self {
        Self(effects.into_iter().collect())
    }

    pub fn contains(&self, effect: Effect) -> bool {
        self.0.contains(&effect)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn is_superset(&self, other: &Self) -> bool {
        self.0.is_superset(&other.0)
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.0.iter().copied()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct RegistryGeneration(String);

impl RegistryGeneration {
    pub(crate) fn from_digest(digest: String) -> Self {
        Self(digest)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct AvailabilityGeneration(u64);

impl AvailabilityGeneration {
    pub fn initial() -> Self {
        Self(1)
    }

    pub fn value(self) -> u64 {
        self.0
    }

    pub(crate) fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
}

#[derive(Clone, Default)]
pub struct CancellationToken(Arc<CancellationState>);

impl CancellationToken {
    pub fn cancel(&self) {
        if !self.0.cancelled.swap(true, Ordering::AcqRel) {
            self.0.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.notify.notified();
            tokio::pin!(notified);
            // Register before observing the atomic flag. A concurrent cancel
            // therefore either sets the flag we observe or wakes this waiter.
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct IdempotencySeed([u8; 32]);

impl IdempotencySeed {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    // C4 uses the request-local seed to derive the retry-stable RPC
    // idempotency key without exposing the seed outside Core.
    #[allow(dead_code)]
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for IdempotencySeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IdempotencySeed(<redacted>)")
    }
}

#[derive(Clone, Debug)]
pub struct RequestContext {
    pub correlation_token: String,
    pub idempotency_seed: IdempotencySeed,
    pub deadline: DateTime<Utc>,
    pub cancellation: CancellationToken,
    pub auth_scope_digest: String,
    pub effect_grants: EffectSet,
    pub registry_generation: RegistryGeneration,
    pub availability_generation: AvailabilityGeneration,
    pub vault: RequestVault,
}

impl RequestContext {
    pub fn has_time_remaining(&self, now: DateTime<Utc>) -> bool {
        !self.cancellation.is_cancelled() && self.deadline > now
    }
}

pub fn validate_sha256_digest(value: &str) -> Result<(), DomainError> {
    if value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(DomainError::InvalidDigest)
    }
}

pub fn validate_trusted_identifier(value: &str) -> Result<(), DomainError> {
    validate_identifier(value, false, b"._-")
}

pub fn validate_revision(value: &str) -> Result<(), DomainError> {
    validate_identifier(value, true, b".+_-")
}

pub fn validate_opaque_identifier(value: &str) -> Result<(), DomainError> {
    validate_identifier(value, true, b"._:-")
}

fn validate_identifier(
    value: &str,
    uppercase_allowed: bool,
    punctuation: &[u8],
) -> Result<(), DomainError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return Err(DomainError::InvalidIdentifier);
    }
    let is_alphanumeric = |byte: u8| {
        byte.is_ascii_digit()
            || byte.is_ascii_lowercase()
            || (uppercase_allowed && byte.is_ascii_uppercase())
    };
    if !is_alphanumeric(bytes[0])
        || !is_alphanumeric(*bytes.last().unwrap_or(&0))
        || bytes
            .iter()
            .any(|byte| !is_alphanumeric(*byte) && !punctuation.contains(byte))
    {
        return Err(DomainError::InvalidIdentifier);
    }
    Ok(())
}

pub fn normalize_media_type(value: &str) -> Result<String, DomainError> {
    validate_media_type(value)?;
    Ok(value.to_ascii_lowercase())
}

fn validate_media_type(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 127 {
        return Err(DomainError::InvalidMediaType);
    }
    let mut components = value.split('/');
    let Some(primary) = components.next() else {
        return Err(DomainError::InvalidMediaType);
    };
    let Some(subtype) = components.next() else {
        return Err(DomainError::InvalidMediaType);
    };
    if components.next().is_some() || !is_mime_token(primary) || !is_mime_token(subtype) {
        return Err(DomainError::InvalidMediaType);
    }
    Ok(())
}

fn is_mime_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&byte))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use chrono::Duration;

    use super::*;

    const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn evidence() -> CapabilityEvidence {
        CapabilityEvidence {
            issuer_implementation_id: "resolver.youtube".into(),
            issuer_revision: "1.0.0".into(),
            method: EvidenceMethod::WrapperContract,
            digest: DIGEST.into(),
        }
    }

    fn capabilities() -> SourceCapabilities {
        SourceCapabilities {
            duration: DurationState::Finite,
            random_access: SupportState::Supported,
            reconnect: SupportState::Supported,
            direct_delivery: SupportState::Unsupported,
            stable_lifetime: SourceStableLifetime::Unbounded,
        }
    }

    fn representation(
        vault: &RequestVault,
        id: &str,
        kinds: &[StreamKind],
    ) -> SourceRepresentation {
        let issued = vault.issue_source(SourceLeaseMaterial {
            url: Url::parse("https://source.example/media").expect("test URL"),
            headers: Vec::new(),
            expires_at: None,
            auth_scope_digest: DIGEST.into(),
            source_origin: "https://source.example".into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        });
        SourceRepresentation {
            id: id.into(),
            locator: issued.locator,
            access: issued.access,
            media_type: Some("video/mp4".into()),
            streams: kinds
                .iter()
                .map(|kind| MediaStream {
                    kind: *kind,
                    codec: None,
                })
                .collect(),
            capabilities: capabilities(),
            evidence: evidence(),
        }
    }

    #[test]
    fn one_representation_can_contain_audio_and_video() {
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-1".into(),
            None,
            DIGEST.into(),
            vec![representation(
                &vault,
                "audiovisual",
                &[StreamKind::Video, StreamKind::Audio],
            )],
        )
        .expect("valid asset");

        assert_eq!(asset.representations.len(), 1);
        assert_eq!(
            asset.stream_kinds(),
            BTreeSet::from([StreamKind::Audio, StreamKind::Video])
        );
    }

    #[test]
    fn audio_and_video_can_be_split_across_representations() {
        let vault = RequestVault::new();
        let asset = MediaAsset::new(
            "asset-2".into(),
            Some(DIGEST.into()),
            DIGEST.into(),
            vec![
                representation(&vault, "video", &[StreamKind::Video]),
                representation(&vault, "audio", &[StreamKind::Audio]),
            ],
        )
        .expect("valid asset");

        assert_eq!(asset.representations.len(), 2);
        assert_eq!(
            asset.stream_kinds(),
            BTreeSet::from([StreamKind::Audio, StreamKind::Video])
        );
    }

    #[test]
    fn unknown_evidence_never_entails_positive_requirements() {
        let now = Utc::now();
        let unknown = SourceCapabilities {
            duration: DurationState::Unknown,
            random_access: SupportState::Unknown,
            reconnect: SupportState::Unknown,
            direct_delivery: SupportState::Unknown,
            stable_lifetime: SourceStableLifetime::Unknown,
        };
        let requirements = PresentationRequirements::new(
            vec!["video/mp4".into()],
            RequirementLevel::Required,
            RequirementLevel::Required,
            RequirementLevel::Required,
            0,
        )
        .expect("valid requirements");

        assert_eq!(
            unknown.requirement_failures(&requirements, Some("video/mp4"), now),
            vec![
                RequirementFailure::Finite,
                RequirementFailure::RandomAccess,
                RequirementFailure::Reconnect,
                RequirementFailure::Lifetime,
            ]
        );
    }

    #[test]
    fn positive_requirement_truth_table_is_one_sided() {
        let now = Utc::now();
        let guarantees = PresentationGuarantees {
            finite: false,
            random_access: false,
            reconnect: false,
            stable_lifetime: PresentationStableLifetime::Until(now + Duration::seconds(30)),
        };
        let unconstrained = PresentationRequirements::new(
            vec!["video/mp4".into()],
            RequirementLevel::Any,
            RequirementLevel::Any,
            RequirementLevel::Any,
            0,
        )
        .expect("valid requirements");
        assert!(guarantees
            .requirement_failures(&unconstrained, "video/mp4", now)
            .is_empty());

        let required = PresentationRequirements::new(
            vec!["application/vnd.apple.mpegurl".into()],
            RequirementLevel::Required,
            RequirementLevel::Required,
            RequirementLevel::Required,
            31,
        )
        .expect("valid requirements");
        assert_eq!(
            guarantees.requirement_failures(&required, "video/mp4", now),
            vec![
                RequirementFailure::MediaType,
                RequirementFailure::Finite,
                RequirementFailure::RandomAccess,
                RequirementFailure::Reconnect,
                RequirementFailure::Lifetime,
            ]
        );
    }

    #[test]
    fn vault_handles_are_request_scoped_and_debug_redacted() {
        let first = RequestVault::new();
        let second = RequestVault::new();
        let issued = first.issue_source(SourceLeaseMaterial {
            url: Url::parse("https://source.example/secret?token=sentinel").expect("test URL"),
            headers: vec![("Authorization".into(), "sentinel".into())],
            expires_at: None,
            auth_scope_digest: DIGEST.into(),
            source_origin: "https://source.example".into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        });
        let lease = issued.locator;

        let first_clone = first.clone();
        assert!(first.materialize_source(first.scope(), &lease).is_some());
        assert!(first_clone
            .materialize_source(first_clone.scope(), &lease)
            .is_some());
        assert!(second.materialize_source(second.scope(), &lease).is_none());
        assert!(!issued.access.is_headerless());
        assert_eq!(format!("{lease:?}"), "SourceLease(<opaque>)");
        assert!(
            !format!("{:?}", first.materialize_source(first.scope(), &lease)).contains("sentinel")
        );
        assert!(!format!("{first:?}").contains("sentinel"));

        let resource = ResourceRef::parse("https://resource.example/?token=sentinel")
            .expect("valid resource URL");
        assert!(!format!("{resource:?}").contains("sentinel"));
    }

    #[test]
    fn cloned_request_context_keeps_one_request_scoped_vault() {
        let context = RequestContext {
            correlation_token: "correlation".into(),
            idempotency_seed: IdempotencySeed::from_bytes([7; 32]),
            deadline: Utc::now() + Duration::seconds(30),
            cancellation: CancellationToken::default(),
            auth_scope_digest: DIGEST.into(),
            effect_grants: EffectSet::from_effects([Effect::Network]),
            registry_generation: RegistryGeneration::from_digest(DIGEST.into()),
            availability_generation: AvailabilityGeneration::initial(),
            vault: RequestVault::new(),
        };
        let issued = context.vault.issue_source(SourceLeaseMaterial {
            url: Url::parse("https://source.example/media").expect("test URL"),
            headers: Vec::new(),
            expires_at: None,
            auth_scope_digest: DIGEST.into(),
            source_origin: "https://source.example".into(),
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        });

        let cloned = context.clone();
        assert!(cloned
            .vault
            .materialize_source(cloned.vault.scope(), &issued.locator)
            .is_some());
        assert!(issued.access.is_headerless());
        assert!(context.has_time_remaining(Utc::now()));
    }

    #[tokio::test]
    async fn cancellation_wait_is_race_safe_before_and_after_registration() {
        let already_cancelled = CancellationToken::default();
        already_cancelled.cancel();
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            already_cancelled.cancelled(),
        )
        .await
        .expect("pre-cancelled token resolves immediately");

        for _ in 0..64 {
            let token = CancellationToken::default();
            let waiter_token = token.clone();
            let waiter = tokio::spawn(async move {
                waiter_token.cancelled().await;
            });
            tokio::task::yield_now().await;
            token.cancel();
            tokio::time::timeout(std::time::Duration::from_millis(100), waiter)
                .await
                .expect("registered waiter is not lost")
                .expect("waiter task succeeds");
        }
    }
}
