use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::domain::{
    CapabilityEvidence, DurationState, Effect, EffectSet, EvidenceMethod, MediaAsset, MediaStream,
    RequestContext, ResourceRef, SourceCapabilities, SourceLeaseMaterial, SourceRepresentation,
    SourceStableLifetime, StreamKind, SupportState, MAX_URL_BYTES,
};
use crate::ports::{
    PortError, PortErrorKind, Resolve, RetryAfterDeltaSeconds, TransportAttemptObservation,
};
use crate::registry::{DescriptorKey, HostingBinding, ImplementationDescriptor, RegistrySnapshot};

pub const YT_DLP_FORMAT_SELECTOR: &str = "bestvideo+bestaudio";
pub const YT_DLP_BUILTIN_ENTRYPOINT: &str = "resolver.yt-dlp-http.v1";
pub const MAX_WRAPPER_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SOURCE_HEADERS: usize = 32;
const MAX_SOURCE_HEADER_BYTES: usize = 32 * 1024;
const MAX_HEADER_NAME_BYTES: usize = 128;
const MAX_HEADER_VALUE_BYTES: usize = 8 * 1024;
const MAX_STDERR_LINE_CHARS: usize = 512;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ResolverConfigError {
    WrapperOrigin,
    ActionPath,
    ResourceHost,
    SourceOrigin,
    HeaderName,
    ResponseBound,
    ImplementationIdentity,
    WrapperAuthorization,
}

impl fmt::Display for ResolverConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let diagnostic = match self {
            Self::WrapperOrigin => "InvalidWrapperOrigin",
            Self::ActionPath => "InvalidActionPath",
            Self::ResourceHost => "InvalidResourceHost",
            Self::SourceOrigin => "InvalidSourceOrigin",
            Self::HeaderName => "InvalidHeaderName",
            Self::ResponseBound => "InvalidResponseBound",
            Self::ImplementationIdentity => "InvalidImplementationIdentity",
            Self::WrapperAuthorization => "InvalidWrapperAuthorization",
        };
        write!(f, "invalid yt-dlp resolver configuration: {diagnostic}")
    }
}

impl std::error::Error for ResolverConfigError {}

#[derive(Clone)]
struct YtDlpResolverConfig {
    wrapper_origin: String,
    action_path: String,
    allowed_resource_hosts: BTreeSet<String>,
    allowed_source_origins: BTreeSet<String>,
    /// DNS suffixes are label-boundary matched for providers such as YouTube
    /// whose signed media URLs use dynamic `*.googlevideo.com` origins. The
    /// issued lease still records the exact observed origin.
    allowed_source_host_suffixes: BTreeSet<String>,
    allowed_source_headers: BTreeSet<String>,
    maximum_response_bytes: usize,
    implementation_id: String,
    implementation_revision: String,
    /// Resolved at the deployment boundary; never deserialized from inline
    /// config or exposed through diagnostics.
    wrapper_authorization: Option<WrapperAuthorization>,
}

impl fmt::Debug for YtDlpResolverConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YtDlpResolverConfig")
            .field("wrapper_origin", &"<redacted>")
            .field("action_path", &"<redacted>")
            .field(
                "allowed_resource_host_count",
                &self.allowed_resource_hosts.len(),
            )
            .field(
                "allowed_source_origin_count",
                &self.allowed_source_origins.len(),
            )
            .field(
                "allowed_source_host_suffix_count",
                &self.allowed_source_host_suffixes.len(),
            )
            .field(
                "allowed_source_header_count",
                &self.allowed_source_headers.len(),
            )
            .field("maximum_response_bytes", &self.maximum_response_bytes)
            .field("implementation_id", &"<redacted>")
            .field("implementation_revision", &"<redacted>")
            .field(
                "wrapper_authorization",
                &self.wrapper_authorization.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone)]
pub(crate) struct WrapperAuthorization(HeaderValue);

impl WrapperAuthorization {
    pub(crate) fn bearer(secret: &str) -> Result<Self, ResolverConfigError> {
        if secret.is_empty() || secret.len() > 8 * 1024 {
            return Err(ResolverConfigError::WrapperAuthorization);
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| ResolverConfigError::WrapperAuthorization)?;
        value.set_sensitive(true);
        Ok(Self(value))
    }
}

impl fmt::Debug for WrapperAuthorization {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WrapperAuthorization(<redacted>)")
    }
}

pub struct YtDlpResolver {
    client: reqwest::Client,
    action_url: Url,
    allowed_resource_hosts: BTreeSet<String>,
    allowed_source_origins: BTreeSet<String>,
    allowed_source_host_suffixes: BTreeSet<String>,
    allowed_source_headers: BTreeSet<String>,
    maximum_response_bytes: usize,
    implementation_id: String,
    implementation_revision: String,
    wrapper_authorization: Option<WrapperAuthorization>,
}

impl fmt::Debug for YtDlpResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YtDlpResolver")
            .field("action_url", &"<redacted>")
            .field(
                "allowed_resource_host_count",
                &self.allowed_resource_hosts.len(),
            )
            .field(
                "allowed_source_origin_count",
                &self.allowed_source_origins.len(),
            )
            .field(
                "allowed_source_host_suffix_count",
                &self.allowed_source_host_suffixes.len(),
            )
            .field("maximum_response_bytes", &self.maximum_response_bytes)
            .field("implementation_id", &self.implementation_id)
            .field("implementation_revision", &self.implementation_revision)
            .finish()
    }
}

impl YtDlpResolver {
    pub(crate) fn validate_snapshot_compatibility(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
    ) -> Result<(), ResolverConfigError> {
        let implementation = registry
            .descriptor(descriptor)
            .ok_or(ResolverConfigError::ImplementationIdentity)?;
        let ImplementationDescriptor::Resolve(resolve) = implementation else {
            return Err(ResolverConfigError::ImplementationIdentity);
        };
        let expected_schemes = BTreeSet::from(["http".to_owned(), "https".to_owned()]);
        let expected_evidence = BTreeSet::from([EvidenceMethod::WrapperContract]);
        let binding = registry
            .binding(descriptor)
            .ok_or(ResolverConfigError::ImplementationIdentity)?;
        if resolve.common.key() != *descriptor
            || resolve.accepted_resource_schemes != expected_schemes
            || resolve.produced_evidence_methods != expected_evidence
            || binding.effect_grants != resolve.common.required_effects
            || !matches!(
                &binding.hosting,
                HostingBinding::Builtin { entrypoint }
                    if entrypoint == YT_DLP_BUILTIN_ENTRYPOINT
            )
        {
            return Err(ResolverConfigError::ImplementationIdentity);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_snapshot(
        registry: &RegistrySnapshot,
        descriptor: &DescriptorKey,
        wrapper_origin: String,
        action_path: String,
        allowed_resource_hosts: BTreeSet<String>,
        allowed_source_origins: BTreeSet<String>,
        allowed_source_host_suffixes: BTreeSet<String>,
        allowed_source_headers: BTreeSet<String>,
        maximum_response_bytes: usize,
        wrapper_authorization: Option<WrapperAuthorization>,
    ) -> Result<Self, ResolverConfigError> {
        Self::validate_snapshot_compatibility(registry, descriptor)?;
        let implementation = registry
            .descriptor(descriptor)
            .ok_or(ResolverConfigError::ImplementationIdentity)?;
        let ImplementationDescriptor::Resolve(resolve) = implementation else {
            return Err(ResolverConfigError::ImplementationIdentity);
        };
        let resolver = Self::new(YtDlpResolverConfig {
            wrapper_origin,
            action_path,
            allowed_resource_hosts,
            allowed_source_origins,
            allowed_source_host_suffixes,
            allowed_source_headers,
            maximum_response_bytes,
            implementation_id: resolve.common.implementation_id.clone(),
            implementation_revision: resolve.common.revision.clone(),
            wrapper_authorization,
        })?;
        if resolver.required_effects() != resolve.common.required_effects {
            return Err(ResolverConfigError::ImplementationIdentity);
        }
        Ok(resolver)
    }

    fn new(config: YtDlpResolverConfig) -> Result<Self, ResolverConfigError> {
        crate::domain::validate_trusted_identifier(&config.implementation_id)
            .map_err(|_| ResolverConfigError::ImplementationIdentity)?;
        crate::domain::validate_revision(&config.implementation_revision)
            .map_err(|_| ResolverConfigError::ImplementationIdentity)?;
        if config.maximum_response_bytes == 0
            || config.maximum_response_bytes > MAX_WRAPPER_RESPONSE_BYTES
        {
            return Err(ResolverConfigError::ResponseBound);
        }

        let wrapper_origin = normalize_origin(&config.wrapper_origin)
            .map_err(|_| ResolverConfigError::WrapperOrigin)?;
        if !config.action_path.starts_with('/')
            || config.action_path.starts_with("//")
            || config.action_path.len() > MAX_URL_BYTES
            || !has_valid_percent_encoding(&config.action_path)
            || config.action_path.contains('?')
            || config.action_path.contains('#')
        {
            return Err(ResolverConfigError::ActionPath);
        }
        let action_url = Url::parse(&format!("{wrapper_origin}{}", config.action_path))
            .map_err(|_| ResolverConfigError::ActionPath)?;
        if action_url.origin().ascii_serialization() != wrapper_origin {
            return Err(ResolverConfigError::ActionPath);
        }

        let allowed_resource_hosts = config
            .allowed_resource_hosts
            .into_iter()
            .map(|host| normalize_domain(&host).ok_or(ResolverConfigError::ResourceHost))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if allowed_resource_hosts.is_empty() {
            return Err(ResolverConfigError::ResourceHost);
        }

        let allowed_source_origins = config
            .allowed_source_origins
            .into_iter()
            .map(|origin| normalize_origin(&origin).map_err(|_| ResolverConfigError::SourceOrigin))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let allowed_source_host_suffixes = config
            .allowed_source_host_suffixes
            .into_iter()
            .map(|suffix| normalize_domain(&suffix).ok_or(ResolverConfigError::SourceOrigin))
            .collect::<Result<BTreeSet<_>, _>>()?;
        if allowed_source_origins.is_empty() && allowed_source_host_suffixes.is_empty() {
            return Err(ResolverConfigError::SourceOrigin);
        }

        if config.allowed_source_headers.len() > MAX_SOURCE_HEADERS {
            return Err(ResolverConfigError::HeaderName);
        }
        let allowed_source_headers = config
            .allowed_source_headers
            .into_iter()
            .map(|name| normalize_allowed_header_name(&name))
            .collect::<Result<BTreeSet<_>, _>>()?;

        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| ResolverConfigError::WrapperOrigin)?;

        Ok(Self {
            client,
            action_url,
            allowed_resource_hosts,
            allowed_source_origins,
            allowed_source_host_suffixes,
            allowed_source_headers,
            maximum_response_bytes: config.maximum_response_bytes,
            implementation_id: config.implementation_id,
            implementation_revision: config.implementation_revision,
            wrapper_authorization: config.wrapper_authorization,
        })
    }

    async fn one_attempt(
        &self,
        resource: &ResourceRef,
        context: &RequestContext,
    ) -> Result<Vec<u8>, PortError> {
        let now = Utc::now();
        if !context.has_time_remaining(now) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        if !context.effect_grants.is_superset(&self.required_effects()) {
            return Err(PortError::new(PortErrorKind::EffectDenied));
        }
        self.validate_resource_host(resource)?;

        let remaining = (context.deadline - now)
            .to_std()
            .unwrap_or_else(|_| Duration::from_millis(1));
        let request = WrapperRequest {
            operation: "resolve",
            url: resource.as_url().as_str(),
            format_selector: YT_DLP_FORMAT_SELECTOR,
            no_playlist: true,
        };
        let mut request_builder = self.client.post(self.action_url.clone()).timeout(remaining);
        if let Some(authorization) = &self.wrapper_authorization {
            request_builder = request_builder.header(AUTHORIZATION, authorization.0.clone());
        }
        let send = request_builder.json(&request).send();
        tokio::pin!(send);
        let response = tokio::select! {
            biased;
            _ = context.cancellation.cancelled() => {
                return Err(PortError::new(PortErrorKind::DeadlineExceeded));
            }
            result = &mut send => result.map_err(|error| transport_error(error, context))?,
        };

        let status = response.status();
        validate_wrapper_response_headers(response.headers(), status.is_success())?;
        if !status.is_success() {
            let retry_after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .and_then(RetryAfterDeltaSeconds::new);
            let kind = match status.as_u16() {
                401 | 403 => PortErrorKind::UnauthorizedUpstream,
                429 | 502 | 503 | 504 => PortErrorKind::Unavailable,
                _ => PortErrorKind::UpstreamFailure,
            };
            return Err(PortError::new(kind).with_attempt_observation(
                TransportAttemptObservation::HttpStatus {
                    status: status.as_u16(),
                    retry_after,
                },
            ));
        }

        let mut response = response;
        let mut body = Vec::new();
        loop {
            let next_chunk = response.chunk();
            tokio::pin!(next_chunk);
            let chunk = tokio::select! {
                biased;
                _ = context.cancellation.cancelled() => {
                    return Err(PortError::new(PortErrorKind::DeadlineExceeded));
                }
                result = &mut next_chunk => {
                    result.map_err(|error| transport_error(error, context))?
                }
            };
            let Some(chunk) = chunk else {
                break;
            };
            if body.len().saturating_add(chunk.len()) > self.maximum_response_bytes {
                return Err(contract_error("wrapper response exceeded configured bound"));
            }
            body.extend_from_slice(&chunk);
        }
        if !context.has_time_remaining(Utc::now()) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        Ok(body)
    }

    fn validate_resource_host(&self, resource: &ResourceRef) -> Result<(), PortError> {
        let Some(Host::Domain(host)) = resource.as_url().host() else {
            return Err(PortError::new(PortErrorKind::InvalidInput));
        };
        if !self.allowed_resource_hosts.contains(host) {
            return Err(PortError::new(PortErrorKind::NotFound)
                .with_safe_detail("resource host is not supported"));
        }
        Ok(())
    }

    fn decode_asset(&self, body: &[u8], context: &RequestContext) -> Result<MediaAsset, PortError> {
        if !context.has_time_remaining(Utc::now()) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        let envelope: WrapperEnvelope = serde_json::from_slice(body)
            .map_err(|_| contract_error("wrapper response envelope is invalid"))?;
        if envelope.exit_code != 0 {
            let diagnostic = safe_stderr_fingerprint(&envelope.stderr);
            return Err(PortError::new(PortErrorKind::UpstreamFailure)
                .with_safe_detail("yt-dlp execution failed")
                .with_private_diagnostic(format!(
                    "yt-dlp exit code {}: {diagnostic}",
                    envelope.exit_code
                )));
        }

        let mut output: YtDlpOutput = serde_json::from_str(&envelope.stdout)
            .map_err(|_| contract_error("yt-dlp output is invalid"))?;
        let revision = sha256_digest(envelope.stdout.as_bytes());
        let duration = classify_duration(output.duration, output.is_live)?;
        let raw_formats = output.take_formats()?;
        let asset_id = output.id;
        let classified = classify_formats(raw_formats)?;

        let mut representations = Vec::with_capacity(classified.len());
        for format in classified {
            representations.push(self.map_format(format, duration, &revision, context)?);
        }

        let asset = MediaAsset::new(
            asset_id,
            Some(revision),
            context.auth_scope_digest.clone(),
            representations,
        )
        .map_err(|_| contract_error("yt-dlp output violates the media asset contract"))?;
        if !context.has_time_remaining(Utc::now()) {
            return Err(PortError::new(PortErrorKind::DeadlineExceeded));
        }
        Ok(asset)
    }

    fn map_format(
        &self,
        classified: ClassifiedFormat,
        duration: DurationState,
        evidence_digest: &str,
        context: &RequestContext,
    ) -> Result<SourceRepresentation, PortError> {
        let format = classified.format;
        let url = validate_locator(&format.url)?;
        let protocol = format
            .protocol
            .as_deref()
            .ok_or_else(|| contract_error("source transport protocol is missing"))?;
        if protocol != url.scheme() {
            return Err(contract_error("source transport protocol is inconsistent"));
        }
        let source_origin =
            origin_of(&url).ok_or_else(|| contract_error("source locator origin is invalid"))?;
        if !source_origin_allowed(
            &url,
            &self.allowed_source_origins,
            &self.allowed_source_host_suffixes,
        ) {
            return Err(contract_error("source locator origin is not allowed"));
        }
        let headers = validate_source_headers(format.http_headers, &self.allowed_source_headers)?;
        let expires_at = source_expiry(&url, format.expires_at.as_deref())?;
        let stable_lifetime = expires_at
            .map(SourceStableLifetime::Until)
            .unwrap_or(SourceStableLifetime::Unknown);
        let random_access = support_state(format.supports_random_access);
        let reconnect = support_state(format.supports_reconnect);
        let contains_audio_and_video = classified.has_audio && classified.has_video;
        let direct_delivery = if contains_audio_and_video && headers.is_empty() {
            SupportState::Supported
        } else {
            SupportState::Unsupported
        };
        let streams = [
            classified.has_video.then(|| MediaStream {
                kind: StreamKind::Video,
                codec: normalized_codec(format.vcodec.as_deref()),
            }),
            classified.has_audio.then(|| MediaStream {
                kind: StreamKind::Audio,
                codec: normalized_codec(format.acodec.as_deref()),
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        let media_type =
            normalized_media_type(format.mime_type.as_deref(), format.ext.as_deref(), &streams)?;
        let issued = context.vault.issue_source(SourceLeaseMaterial {
            url,
            headers,
            expires_at,
            auth_scope_digest: context.auth_scope_digest.clone(),
            source_origin,
            allowed_effects: EffectSet::from_effects([Effect::Network]),
        });

        Ok(SourceRepresentation {
            id: format.format_id,
            locator: issued.locator,
            access: issued.access,
            media_type,
            streams,
            capabilities: SourceCapabilities {
                duration,
                random_access,
                reconnect,
                direct_delivery,
                stable_lifetime,
            },
            evidence: CapabilityEvidence {
                issuer_implementation_id: self.implementation_id.clone(),
                issuer_revision: self.implementation_revision.clone(),
                method: EvidenceMethod::WrapperContract,
                digest: evidence_digest.to_owned(),
            },
        })
    }
}

#[async_trait]
impl Resolve for YtDlpResolver {
    fn required_effects(&self) -> EffectSet {
        if self.wrapper_authorization.is_some() {
            EffectSet::from_effects([Effect::Network, Effect::Secret])
        } else {
            EffectSet::from_effects([Effect::Network])
        }
    }

    async fn resolve(
        &self,
        resource: &ResourceRef,
        context: &RequestContext,
    ) -> Result<MediaAsset, PortError> {
        let body = self.one_attempt(resource, context).await?;
        self.decode_asset(&body, context)
    }
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct WrapperRequest<'a> {
    operation: &'static str,
    url: &'a str,
    format_selector: &'static str,
    no_playlist: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrapperEnvelope {
    exit_code: i64,
    stdout: String,
    stderr: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct YtDlpOutput {
    id: String,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    is_live: Option<bool>,
    #[serde(default)]
    requested_formats: Option<Vec<YtDlpFormat>>,
    #[serde(default)]
    format_id: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    vcodec: Option<String>,
    #[serde(default)]
    acodec: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    supports_random_access: Option<bool>,
    #[serde(default)]
    supports_reconnect: Option<bool>,
}

impl YtDlpOutput {
    fn take_formats(&mut self) -> Result<Vec<YtDlpFormat>, PortError> {
        let has_root_format = self.format_id.is_some()
            || self.url.is_some()
            || self.mime_type.is_some()
            || self.ext.is_some()
            || self.vcodec.is_some()
            || self.acodec.is_some()
            || self.protocol.is_some()
            || !self.http_headers.is_empty()
            || self.expires_at.is_some()
            || self.supports_random_access.is_some()
            || self.supports_reconnect.is_some();

        match (self.requested_formats.take(), has_root_format) {
            (Some(formats), false) if !formats.is_empty() => Ok(formats),
            (None, true) => Ok(vec![YtDlpFormat {
                format_id: self
                    .format_id
                    .take()
                    .ok_or_else(|| contract_error("single format is missing its identifier"))?,
                url: self
                    .url
                    .take()
                    .ok_or_else(|| contract_error("single format is missing its locator"))?,
                mime_type: self.mime_type.take(),
                ext: self.ext.take(),
                vcodec: self.vcodec.take(),
                acodec: self.acodec.take(),
                protocol: self.protocol.take(),
                http_headers: std::mem::take(&mut self.http_headers),
                expires_at: self.expires_at.take(),
                supports_random_access: self.supports_random_access.take(),
                supports_reconnect: self.supports_reconnect.take(),
            }]),
            _ => Err(contract_error("yt-dlp source set is missing or ambiguous")),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct YtDlpFormat {
    format_id: String,
    url: String,
    #[serde(default)]
    mime_type: Option<String>,
    #[serde(default)]
    ext: Option<String>,
    #[serde(default)]
    vcodec: Option<String>,
    #[serde(default)]
    acodec: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    supports_random_access: Option<bool>,
    #[serde(default)]
    supports_reconnect: Option<bool>,
}

struct ClassifiedFormat {
    format: YtDlpFormat,
    has_audio: bool,
    has_video: bool,
}

fn classify_formats(formats: Vec<YtDlpFormat>) -> Result<Vec<ClassifiedFormat>, PortError> {
    if !(1..=2).contains(&formats.len()) {
        return Err(contract_error(
            "yt-dlp source streams are missing or ambiguous",
        ));
    }
    let mut ids = BTreeSet::new();
    let mut classified = Vec::with_capacity(formats.len());
    for format in formats {
        if !ids.insert(format.format_id.clone()) {
            return Err(contract_error(
                "yt-dlp returned a duplicate format identifier",
            ));
        }
        let has_audio = codec_is_present(format.acodec.as_deref());
        let has_video = codec_is_present(format.vcodec.as_deref());
        if !has_audio && !has_video {
            return Err(contract_error("yt-dlp format has no media streams"));
        }
        classified.push(ClassifiedFormat {
            format,
            has_audio,
            has_video,
        });
    }

    let valid = match classified.as_slice() {
        [only] => only.has_audio && only.has_video,
        [first, second] => {
            (first.has_audio && !first.has_video && second.has_video && !second.has_audio)
                || (first.has_video && !first.has_audio && second.has_audio && !second.has_video)
        }
        _ => false,
    };
    if !valid {
        return Err(contract_error(
            "yt-dlp source streams are missing or ambiguous",
        ));
    }
    Ok(classified)
}

fn codec_is_present(codec: Option<&str>) -> bool {
    codec.is_some_and(|codec| !codec.is_empty() && !codec.eq_ignore_ascii_case("none"))
}

fn normalized_codec(codec: Option<&str>) -> Option<String> {
    codec
        .filter(|codec| codec_is_present(Some(codec)))
        .map(str::to_owned)
}

fn classify_duration(
    duration: Option<f64>,
    is_live: Option<bool>,
) -> Result<DurationState, PortError> {
    if duration.is_some_and(|value| !value.is_finite() || value < 0.0) {
        return Err(contract_error("yt-dlp duration is invalid"));
    }
    match is_live {
        Some(true) if duration.is_some() => Err(contract_error("live duration is ambiguous")),
        Some(true) => Ok(DurationState::Open),
        Some(false) if duration.is_some() => Ok(DurationState::Finite),
        None if duration.is_some() => Ok(DurationState::Finite),
        _ => Ok(DurationState::Unknown),
    }
}

fn support_state(value: Option<bool>) -> SupportState {
    match value {
        Some(true) => SupportState::Supported,
        Some(false) => SupportState::Unsupported,
        None => SupportState::Unknown,
    }
}

fn normalized_media_type(
    supplied: Option<&str>,
    extension: Option<&str>,
    streams: &[MediaStream],
) -> Result<Option<String>, PortError> {
    if let Some(supplied) = supplied {
        return crate::domain::normalize_media_type(supplied)
            .map(Some)
            .map_err(|_| contract_error("source media type is invalid"));
    }
    let has_video = streams
        .iter()
        .any(|stream| stream.kind == StreamKind::Video);
    let inferred = match (extension.map(str::to_ascii_lowercase).as_deref(), has_video) {
        (Some("mp4" | "m4v"), _) => Some("video/mp4"),
        (Some("m4a"), false) => Some("audio/mp4"),
        (Some("webm"), true) => Some("video/webm"),
        (Some("webm"), false) => Some("audio/webm"),
        (Some("mp3"), false) => Some("audio/mpeg"),
        _ => None,
    };
    Ok(inferred.map(str::to_owned))
}

fn validate_locator(value: &str) -> Result<Url, PortError> {
    if value.len() > MAX_URL_BYTES {
        return Err(contract_error("source locator exceeds the URL bound"));
    }
    if !has_valid_percent_encoding(value) {
        return Err(contract_error("source locator percent encoding is invalid"));
    }
    let url = Url::parse(value).map_err(|_| contract_error("source locator is invalid"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.port_or_known_default().is_none()
        || url.fragment().is_some()
    {
        return Err(contract_error("source locator is unsafe"));
    }
    Ok(url)
}

fn validate_source_headers(
    headers: BTreeMap<String, String>,
    allowed: &BTreeSet<String>,
) -> Result<Vec<(String, String)>, PortError> {
    if headers.len() > MAX_SOURCE_HEADERS {
        return Err(contract_error("source headers exceed the count bound"));
    }
    let total_bytes = headers
        .iter()
        .try_fold(0usize, |total, (name, value)| {
            total.checked_add(name.len())?.checked_add(value.len())
        })
        .ok_or_else(|| contract_error("source headers exceed the byte bound"))?;
    if total_bytes > MAX_SOURCE_HEADER_BYTES {
        return Err(contract_error("source headers exceed the byte bound"));
    }

    let mut normalized = BTreeMap::new();
    for (name, value) in headers {
        if name.len() > MAX_HEADER_NAME_BYTES || value.len() > MAX_HEADER_VALUE_BYTES {
            return Err(contract_error("source header exceeds its field bound"));
        }
        let name = normalize_source_header_name(&name)?;
        if !allowed.contains(&name) || HeaderValue::from_str(&value).is_err() {
            return Err(contract_error("source header is not allowed"));
        }
        if normalized.insert(name, value).is_some() {
            return Err(contract_error("source header name is ambiguous"));
        }
    }
    Ok(normalized.into_iter().collect())
}

fn validate_wrapper_response_headers(
    headers: &HeaderMap,
    require_json: bool,
) -> Result<(), PortError> {
    if headers.len() > MAX_SOURCE_HEADERS {
        return Err(contract_error(
            "wrapper response headers exceed the count bound",
        ));
    }
    let total_bytes = headers.iter().try_fold(0usize, |total, (name, value)| {
        if name.as_str().len() > MAX_HEADER_NAME_BYTES
            || value.as_bytes().len() > MAX_HEADER_VALUE_BYTES
        {
            return None;
        }
        total
            .checked_add(name.as_str().len())?
            .checked_add(value.as_bytes().len())
    });
    if total_bytes.is_none_or(|total| total > MAX_SOURCE_HEADER_BYTES) {
        return Err(contract_error(
            "wrapper response headers exceed the byte bound",
        ));
    }
    if require_json {
        let is_json = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));
        if !is_json {
            return Err(contract_error("wrapper response content type is invalid"));
        }
    }
    Ok(())
}

fn normalize_allowed_header_name(value: &str) -> Result<String, ResolverConfigError> {
    let normalized = value.to_ascii_lowercase();
    if normalize_source_header_name(&normalized).is_err() {
        return Err(ResolverConfigError::HeaderName);
    }
    Ok(normalized)
}

fn normalize_source_header_name(value: &str) -> Result<String, PortError> {
    let normalized = value.to_ascii_lowercase();
    if HeaderName::from_bytes(normalized.as_bytes()).is_err()
        || matches!(
            normalized.as_str(),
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
    {
        return Err(contract_error("source header name is unsafe"));
    }
    Ok(normalized)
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

fn source_expiry(
    url: &Url,
    supplied_expiry: Option<&str>,
) -> Result<Option<DateTime<Utc>>, PortError> {
    let supplied = supplied_expiry
        .map(|value| {
            DateTime::parse_from_rfc3339(value)
                .map(|value| value.with_timezone(&Utc))
                .map_err(|_| contract_error("source expiry is invalid"))
        })
        .transpose()?;
    let query_expiries = url
        .query_pairs()
        .filter(|(name, _)| name == "expire")
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    let query = match query_expiries.as_slice() {
        [] => None,
        [value] => {
            let seconds = value
                .parse::<i64>()
                .ok()
                .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0))
                .ok_or_else(|| contract_error("source expiry query is invalid"))?;
            Some(seconds)
        }
        _ => return Err(contract_error("source expiry query is ambiguous")),
    };
    match (supplied, query) {
        (Some(supplied), Some(query)) if supplied != query => {
            Err(contract_error("source expiry evidence disagrees"))
        }
        (Some(value), _) | (_, Some(value)) => Ok(Some(value)),
        (None, None) => Ok(None),
    }
}

fn normalize_domain(value: &str) -> Option<String> {
    if value.is_empty() || value.ends_with('.') || value != value.to_ascii_lowercase() {
        return None;
    }
    match Host::parse(value).ok()? {
        Host::Domain(domain) if domain == value => Some(domain),
        _ => None,
    }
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

fn origin_of(url: &Url) -> Option<String> {
    (!url.origin().ascii_serialization().eq("null")).then(|| url.origin().ascii_serialization())
}

fn source_origin_allowed(
    url: &Url,
    exact_origins: &BTreeSet<String>,
    host_suffixes: &BTreeSet<String>,
) -> bool {
    let origin = url.origin().ascii_serialization();
    if exact_origins.contains(&origin) {
        return true;
    }
    if url.scheme() != "https" || url.port().is_some_and(|port| port != 443) {
        return false;
    }
    let Some(Host::Domain(host)) = url.host() else {
        return false;
    };
    host_suffixes.iter().any(|suffix| {
        host == suffix
            || host
                .strip_suffix(suffix)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

fn safe_stderr_fingerprint(stderr: &str) -> String {
    let line = stderr
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_STDERR_LINE_CHARS)
        .collect::<String>();
    format!(
        "stderr-line-chars={};stderr-line-digest={}",
        line.chars().count(),
        sha256_digest(line.as_bytes())
    )
}

fn sha256_digest(value: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(value))
}

fn contract_error(private_diagnostic: &'static str) -> PortError {
    PortError::new(PortErrorKind::ContractViolation)
        .with_safe_detail("resolver returned an invalid response")
        .with_private_diagnostic(private_diagnostic)
}

fn transport_error(error: reqwest::Error, context: &RequestContext) -> PortError {
    if error.is_timeout() || !context.has_time_remaining(Utc::now()) {
        PortError::new(PortErrorKind::DeadlineExceeded)
    } else {
        PortError::new(PortErrorKind::UpstreamFailure)
            .with_private_diagnostic("wrapper transport disconnected")
            .with_attempt_observation(TransportAttemptObservation::Disconnect)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{header::LOCATION, HeaderMap as AxumHeaderMap, StatusCode};
    use axum::response::Response;
    use axum::routing::post;
    use axum::{Json, Router};
    use chrono::Duration as ChronoDuration;
    use serde_json::{json, Value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::Notify;

    use crate::domain::{
        AvailabilityGeneration, CancellationToken, IdempotencySeed, RegistryGeneration,
    };

    use super::*;

    const DIGEST: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn context() -> RequestContext {
        context_with_effects(EffectSet::from_effects([Effect::Network]))
    }

    fn context_with_effects(effect_grants: EffectSet) -> RequestContext {
        RequestContext {
            correlation_token: "test-correlation".into(),
            idempotency_seed: IdempotencySeed::from_bytes([3; 32]),
            deadline: Utc::now() + ChronoDuration::seconds(10),
            cancellation: CancellationToken::default(),
            auth_scope_digest: DIGEST.into(),
            effect_grants,
            registry_generation: RegistryGeneration::from_digest(DIGEST.into()),
            availability_generation: AvailabilityGeneration::initial(),
            vault: crate::domain::RequestVault::new(),
        }
    }

    fn config(wrapper_origin: impl Into<String>) -> YtDlpResolverConfig {
        YtDlpResolverConfig {
            wrapper_origin: wrapper_origin.into(),
            action_path: "/resolve".into(),
            allowed_resource_hosts: BTreeSet::from(["www.youtube.com".into()]),
            allowed_source_origins: BTreeSet::from(["https://cdn.example".into()]),
            allowed_source_host_suffixes: BTreeSet::new(),
            allowed_source_headers: BTreeSet::from(["user-agent".into()]),
            maximum_response_bytes: MAX_WRAPPER_RESPONSE_BYTES,
            implementation_id: "resolver.youtube".into(),
            implementation_revision: "1.0.0".into(),
            wrapper_authorization: None,
        }
    }

    fn resolver() -> YtDlpResolver {
        YtDlpResolver::new(config("https://wrapper.example")).expect("valid resolver")
    }

    fn envelope(stdout: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&stdout).expect("serialize stdout"),
            "stderr": ""
        }))
        .expect("serialize envelope")
    }

    fn format(id: &str, url: &str, video_codec: Option<&str>, audio_codec: Option<&str>) -> Value {
        json!({
            "format_id": id,
            "url": url,
            "mime_type": if video_codec.is_some() { "video/mp4" } else { "audio/mp4" },
            "vcodec": video_codec,
            "acodec": audio_codec,
            "protocol": "https",
            "http_headers": {},
            "supports_random_access": true,
            "supports_reconnect": true
        })
    }

    #[test]
    fn semantic_split_mapping_is_independent_of_array_order() {
        for formats in [
            vec![
                format(
                    "audio",
                    "https://cdn.example/audio?expire=2000000000",
                    None,
                    Some("mp4a"),
                ),
                format(
                    "video",
                    "https://cdn.example/video?expire=2000000000",
                    Some("avc1"),
                    None,
                ),
            ],
            vec![
                format(
                    "video",
                    "https://cdn.example/video?expire=2000000000",
                    Some("avc1"),
                    None,
                ),
                format(
                    "audio",
                    "https://cdn.example/audio?expire=2000000000",
                    None,
                    Some("mp4a"),
                ),
            ],
        ] {
            let stdout = json!({
                "id": "asset-1",
                "duration": 120.0,
                "is_live": false,
                "requested_formats": formats
            });
            let asset = resolver()
                .decode_asset(&envelope(stdout), &context())
                .expect("valid split result in either source order");

            assert_eq!(asset.representations.len(), 2);
            assert_eq!(
                asset.stream_kinds(),
                BTreeSet::from([StreamKind::Audio, StreamKind::Video])
            );
            for representation in &asset.representations {
                assert_eq!(
                    representation.stream_kinds(),
                    BTreeSet::from([match representation.id.as_str() {
                        "audio" => StreamKind::Audio,
                        "video" => StreamKind::Video,
                        _ => panic!("unexpected representation"),
                    }])
                );
            }
        }
    }

    #[test]
    fn accepts_one_unambiguous_audio_video_source() {
        let stdout = json!({
            "id": "asset-av",
            "duration": 60.0,
            "is_live": false,
            "format_id": "av",
            "url": "https://cdn.example/media?expire=2000000000",
            "mime_type": "video/mp4",
            "vcodec": "avc1",
            "acodec": "mp4a",
            "protocol": "https",
            "http_headers": {},
            "supports_random_access": true,
            "supports_reconnect": true
        });
        let asset = resolver()
            .decode_asset(&envelope(stdout), &context())
            .expect("valid A/V result");

        assert_eq!(asset.representations.len(), 1);
        assert_eq!(
            asset.representations[0].stream_kinds(),
            BTreeSet::from([StreamKind::Audio, StreamKind::Video])
        );
        assert_eq!(
            asset.representations[0].capabilities.direct_delivery,
            SupportState::Supported
        );
    }

    #[test]
    fn dynamic_googlevideo_hosts_use_label_boundary_https_policy() {
        let mut resolver_config = config("https://wrapper.example");
        resolver_config.allowed_source_origins.clear();
        resolver_config.allowed_source_host_suffixes = BTreeSet::from(["googlevideo.com".into()]);
        let resolver = YtDlpResolver::new(resolver_config).expect("valid suffix policy");
        let context = context();
        let stdout = json!({
            "id": "asset-googlevideo",
            "duration": 60.0,
            "format_id": "av",
            "url": "https://rr1---sn-test.googlevideo.com/videoplayback?expire=2000000000",
            "mime_type": "video/mp4",
            "vcodec": "avc1",
            "acodec": "mp4a",
            "protocol": "https",
            "http_headers": {}
        });
        resolver
            .decode_asset(&envelope(stdout), &context)
            .expect("dynamic provider host is allowed");

        let lookalike = json!({
            "id": "asset-lookalike",
            "duration": 60.0,
            "format_id": "av",
            "url": "https://notgooglevideo.com/videoplayback",
            "mime_type": "video/mp4",
            "vcodec": "avc1",
            "acodec": "mp4a",
            "protocol": "https",
            "http_headers": {}
        });
        assert_eq!(
            resolver
                .decode_asset(&envelope(lookalike), &context)
                .expect_err("suffix lookalike must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );

        for disallowed in [
            "http://rr1---sn-test.googlevideo.com/videoplayback",
            "https://rr1---sn-test.googlevideo.com:8443/videoplayback",
            "https://127.0.0.1/videoplayback",
        ] {
            let url = Url::parse(disallowed).expect("test URL");
            assert!(!source_origin_allowed(
                &url,
                &BTreeSet::new(),
                &BTreeSet::from(["googlevideo.com".into()]),
            ));
        }
    }

    #[test]
    fn source_header_field_bounds_are_enforced_in_utf8_bytes() {
        let long_name = format!("x{}", "a".repeat(MAX_HEADER_NAME_BYTES));
        assert!(validate_source_headers(
            BTreeMap::from([(long_name.clone(), "value".into())]),
            &BTreeSet::from([long_name]),
        )
        .is_err());

        let oversized_utf8 = "é".repeat(MAX_HEADER_VALUE_BYTES / 2 + 1);
        assert!(validate_source_headers(
            BTreeMap::from([("user-agent".into(), oversized_utf8)]),
            &BTreeSet::from(["user-agent".into()]),
        )
        .is_err());
    }

    #[test]
    fn resolver_config_bounds_action_paths_and_header_allowlists() {
        let mut invalid_path = config("https://wrapper.example");
        invalid_path.action_path = "/resolve/%".into();
        assert!(matches!(
            YtDlpResolver::new(invalid_path),
            Err(ResolverConfigError::ActionPath)
        ));

        let mut oversized_headers = config("https://wrapper.example");
        oversized_headers.allowed_source_headers = (0..=MAX_SOURCE_HEADERS)
            .map(|index| format!("x-source-{index}"))
            .collect();
        assert!(matches!(
            YtDlpResolver::new(oversized_headers),
            Err(ResolverConfigError::HeaderName)
        ));
    }

    #[test]
    fn rejects_missing_duplicate_and_ambiguous_formats() {
        let cases = [
            json!({
                "id": "missing",
                "duration": 1.0,
                "requested_formats": []
            }),
            json!({
                "id": "duplicate",
                "duration": 1.0,
                "requested_formats": [
                    format("same", "https://cdn.example/audio", None, Some("mp4a")),
                    format("same", "https://cdn.example/video", Some("avc1"), None)
                ]
            }),
            json!({
                "id": "ambiguous",
                "duration": 1.0,
                "requested_formats": [
                    format("video-1", "https://cdn.example/video-1", Some("avc1"), None),
                    format("video-2", "https://cdn.example/video-2", Some("vp9"), None)
                ]
            }),
            json!({
                "id": "extra",
                "duration": 1.0,
                "requested_formats": [
                    format("audio", "https://cdn.example/audio", None, Some("mp4a")),
                    format("video", "https://cdn.example/video", Some("avc1"), None),
                    format("av", "https://cdn.example/av", Some("avc1"), Some("mp4a"))
                ]
            }),
        ];

        for case in cases {
            let error = resolver()
                .decode_asset(&envelope(case), &context())
                .expect_err("invalid source set");
            assert_eq!(error.kind(), PortErrorKind::ContractViolation);
        }
    }

    #[test]
    fn rejects_malformed_unknown_and_nonzero_envelopes_without_leaking_stderr() {
        let malformed = resolver()
            .decode_asset(br#"{"exit_code":0,"stdout":"{}"}"#, &context())
            .expect_err("missing stderr must fail strict DTO");
        assert_eq!(malformed.kind(), PortErrorKind::ContractViolation);

        let unknown = serde_json::to_vec(&json!({
            "exit_code": 0,
            "stdout": "{}",
            "stderr": "",
            "unexpected": true
        }))
        .expect("serialize unknown envelope");
        assert_eq!(
            resolver()
                .decode_asset(&unknown, &context())
                .expect_err("unknown field must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );

        let failed = serde_json::to_vec(&json!({
            "exit_code": 7,
            "stdout": "not-json-with-sentinel",
            "stderr": format!("  sentinel{}\nignored", "x".repeat(600))
        }))
        .expect("serialize failed envelope");
        let error = resolver()
            .decode_asset(&failed, &context())
            .expect_err("nonzero exit must win over stdout parsing");
        assert_eq!(error.kind(), PortErrorKind::UpstreamFailure);
        assert_eq!(error.safe_detail(), Some("yt-dlp execution failed"));
        assert!(!format!("{error}").contains("sentinel"));
        assert!(!format!("{error:?}").contains("sentinel"));
        assert!(error
            .private_diagnostic()
            .is_some_and(|value| value.chars().count() <= 512 + 20));
    }

    #[test]
    fn cancelled_context_is_rejected_at_the_decode_boundary() {
        let context = context();
        context.cancellation.cancel();
        let stdout = json!({
            "id": "cancelled",
            "duration": 1.0,
            "format_id": "av",
            "url": "https://cdn.example/media",
            "mime_type": "video/mp4",
            "vcodec": "avc1",
            "acodec": "mp4a",
            "protocol": "https",
            "http_headers": {}
        });
        assert_eq!(
            resolver()
                .decode_asset(&envelope(stdout), &context)
                .expect_err("cancelled validation must not return an asset")
                .kind(),
            PortErrorKind::DeadlineExceeded
        );
    }

    #[test]
    fn rejects_unsafe_locator_origin_and_headers() {
        let cases = [
            format(
                "av",
                "https://evil.example/media",
                Some("avc1"),
                Some("mp4a"),
            ),
            format(
                "av",
                "https://user:secret@cdn.example/media",
                Some("avc1"),
                Some("mp4a"),
            ),
            json!({
                "format_id": "av",
                "url": "https://cdn.example/media",
                "mime_type": "video/mp4",
                "vcodec": "avc1",
                "acodec": "mp4a",
                "protocol": "https",
                "http_headers": {"Authorization": "sentinel"}
            }),
            json!({
                "format_id": "av",
                "url": "https://cdn.example/media",
                "mime_type": "video/mp4",
                "vcodec": "avc1",
                "acodec": "mp4a",
                "protocol": "https",
                "http_headers": {"User-Agent": "ok", "user-agent": "ambiguous"}
            }),
        ];
        for source in cases {
            let stdout = json!({
                "id": "unsafe",
                "duration": 1.0,
                "is_live": false,
                "requested_formats": [source]
            });
            let error = resolver()
                .decode_asset(&envelope(stdout), &context())
                .expect_err("unsafe source must fail");
            assert_eq!(error.kind(), PortErrorKind::ContractViolation);
            assert!(!format!("{error:?}").contains("sentinel"));
        }
    }

    #[derive(Clone)]
    struct CaptureState {
        requests: Arc<Mutex<Vec<Value>>>,
        authorizations: Arc<Mutex<Vec<Option<String>>>>,
        attempts: Arc<AtomicUsize>,
    }

    async fn successful_wrapper(
        State(state): State<CaptureState>,
        headers: AxumHeaderMap,
        Json(request): Json<Value>,
    ) -> Json<Value> {
        state.attempts.fetch_add(1, Ordering::SeqCst);
        state.requests.lock().unwrap().push(request);
        state.authorizations.lock().unwrap().push(
            headers
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        );
        Json(json!({
            "exit_code": 0,
            "stdout": serde_json::to_string(&json!({
                "id": "network-asset",
                "duration": 10.0,
                "is_live": false,
                "format_id": "av",
                "url": "https://cdn.example/media?expire=2000000000",
                "mime_type": "video/mp4",
                "vcodec": "avc1",
                "acodec": "mp4a",
                "protocol": "https",
                "http_headers": {}
            })).unwrap(),
            "stderr": ""
        }))
    }

    async fn unavailable_wrapper(State(attempts): State<Arc<AtomicUsize>>) -> StatusCode {
        attempts.fetch_add(1, Ordering::SeqCst);
        StatusCode::SERVICE_UNAVAILABLE
    }

    async fn oversized_wrapper() -> String {
        "x".repeat(256)
    }

    #[derive(Clone)]
    struct RedirectState {
        location: String,
        attempts: Arc<AtomicUsize>,
        authorizations: Arc<Mutex<Vec<Option<String>>>>,
    }

    async fn redirecting_wrapper(
        State(state): State<RedirectState>,
        headers: AxumHeaderMap,
    ) -> Response {
        state.attempts.fetch_add(1, Ordering::SeqCst);
        state.authorizations.lock().unwrap().push(
            headers
                .get(AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        );
        Response::builder()
            .status(StatusCode::FOUND)
            .header(LOCATION, state.location)
            .body(Body::empty())
            .expect("valid redirect response")
    }

    async fn redirected_target(State(attempts): State<Arc<AtomicUsize>>) -> StatusCode {
        attempts.fetch_add(1, Ordering::SeqCst);
        StatusCode::OK
    }

    async fn pending_wrapper(State(started): State<Arc<Notify>>) -> Response {
        started.notify_one();
        std::future::pending::<Response>().await
    }

    async fn spawn(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test listener");
        let address = listener.local_addr().expect("test listener address");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test app");
        });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn sends_explicit_selector_and_performs_one_success_attempt() {
        let state = CaptureState {
            requests: Arc::new(Mutex::new(Vec::new())),
            authorizations: Arc::new(Mutex::new(Vec::new())),
            attempts: Arc::new(AtomicUsize::new(0)),
        };
        let origin = spawn(
            Router::new()
                .route("/resolve", post(successful_wrapper))
                .with_state(state.clone()),
        )
        .await;
        let mut resolver_config = config(origin);
        resolver_config.wrapper_authorization = Some(
            WrapperAuthorization::bearer("wrapper-secret-sentinel")
                .expect("valid wrapper credential"),
        );
        assert!(!format!("{resolver_config:?}").contains("wrapper-secret-sentinel"));
        let resolver = YtDlpResolver::new(resolver_config).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let privileged_context =
            context_with_effects(EffectSet::from_effects([Effect::Network, Effect::Secret]));
        resolver
            .resolve(&resource, &privileged_context)
            .await
            .expect("successful resolve");

        assert_eq!(state.attempts.load(Ordering::SeqCst), 1);
        let requests = state.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["operation"], "resolve");
        assert_eq!(requests[0]["format_selector"], YT_DLP_FORMAT_SELECTOR);
        assert_eq!(requests[0]["no_playlist"], true);
        assert_eq!(
            state.authorizations.lock().unwrap().as_slice(),
            [Some("Bearer wrapper-secret-sentinel".into())]
        );
        assert!(!format!("{resolver:?}").contains("wrapper-secret-sentinel"));
    }

    #[tokio::test]
    async fn wrapper_auth_requires_network_and_secret_before_transport() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let origin = spawn(
            Router::new()
                .route("/resolve", post(unavailable_wrapper))
                .with_state(attempts.clone()),
        )
        .await;
        let mut resolver_config = config(origin);
        resolver_config.wrapper_authorization = Some(
            WrapperAuthorization::bearer("wrapper-secret-sentinel")
                .expect("valid wrapper credential"),
        );
        let resolver = YtDlpResolver::new(resolver_config).expect("valid resolver");
        assert_eq!(
            resolver.required_effects(),
            EffectSet::from_effects([Effect::Network, Effect::Secret])
        );
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        assert_eq!(
            resolver
                .resolve(&resource, &context())
                .await
                .expect_err("secret effect is required")
                .kind(),
            PortErrorKind::EffectDenied
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn redirect_is_not_followed_and_authorization_never_reaches_second_origin() {
        let redirected_attempts = Arc::new(AtomicUsize::new(0));
        let redirected_origin = spawn(
            Router::new()
                .route("/capture", post(redirected_target))
                .with_state(redirected_attempts.clone()),
        )
        .await;
        let initial_attempts = Arc::new(AtomicUsize::new(0));
        let authorizations = Arc::new(Mutex::new(Vec::new()));
        let initial_origin = spawn(
            Router::new()
                .route("/resolve", post(redirecting_wrapper))
                .with_state(RedirectState {
                    location: format!("{redirected_origin}/capture"),
                    attempts: initial_attempts.clone(),
                    authorizations: authorizations.clone(),
                }),
        )
        .await;
        let mut resolver_config = config(initial_origin);
        resolver_config.wrapper_authorization = Some(
            WrapperAuthorization::bearer("wrapper-secret-sentinel")
                .expect("valid wrapper credential"),
        );
        let resolver = YtDlpResolver::new(resolver_config).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let privileged_context =
            context_with_effects(EffectSet::from_effects([Effect::Network, Effect::Secret]));
        let error = resolver
            .resolve(&resource, &privileged_context)
            .await
            .expect_err("redirect response must not be followed");

        assert_eq!(error.kind(), PortErrorKind::UpstreamFailure);
        assert_eq!(initial_attempts.load(Ordering::SeqCst), 1);
        assert_eq!(redirected_attempts.load(Ordering::SeqCst), 0);
        assert_eq!(
            authorizations.lock().unwrap().as_slice(),
            [Some("Bearer wrapper-secret-sentinel".into())]
        );
    }

    #[tokio::test]
    async fn active_cancellation_interrupts_send_and_body_reads() {
        let started = Arc::new(Notify::new());
        let origin = spawn(
            Router::new()
                .route("/resolve", post(pending_wrapper))
                .with_state(started.clone()),
        )
        .await;
        let resolver = YtDlpResolver::new(config(origin)).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let send_context = context();
        let cancellation = send_context.cancellation.clone();
        let resolve = tokio::spawn(async move { resolver.resolve(&resource, &send_context).await });
        tokio::time::timeout(Duration::from_secs(1), started.notified())
            .await
            .expect("wrapper request started");
        cancellation.cancel();
        let send_error = tokio::time::timeout(Duration::from_secs(1), resolve)
            .await
            .expect("cancelled send returned")
            .expect("resolve task completed")
            .expect_err("cancelled send must fail");
        assert_eq!(send_error.kind(), PortErrorKind::DeadlineExceeded);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind streaming server");
        let address = listener.local_addr().expect("streaming server address");
        let body_started = Arc::new(Notify::new());
        let body_started_server = body_started.clone();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept request");
            let mut request = vec![0; 4096];
            let _ = socket.read(&mut request).await.expect("read request");
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{",
                )
                .await
                .expect("write partial response");
            body_started_server.notify_one();
            std::future::pending::<()>().await;
        });
        let resolver =
            YtDlpResolver::new(config(format!("http://{address}"))).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let body_context = context();
        let cancellation = body_context.cancellation.clone();
        let resolve = tokio::spawn(async move { resolver.resolve(&resource, &body_context).await });
        tokio::time::timeout(Duration::from_secs(1), body_started.notified())
            .await
            .expect("response body started");
        cancellation.cancel();
        let body_error = tokio::time::timeout(Duration::from_secs(1), resolve)
            .await
            .expect("cancelled body returned")
            .expect("resolve task completed")
            .expect_err("cancelled body must fail");
        assert_eq!(body_error.kind(), PortErrorKind::DeadlineExceeded);
    }

    #[tokio::test]
    async fn status_is_observed_once_without_transport_retry() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let origin = spawn(
            Router::new()
                .route("/resolve", post(unavailable_wrapper))
                .with_state(attempts.clone()),
        )
        .await;
        let resolver = YtDlpResolver::new(config(origin)).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let error = resolver
            .resolve(&resource, &context())
            .await
            .expect_err("503 must fail one attempt");

        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        assert!(matches!(
            error.attempt_observation(),
            Some(TransportAttemptObservation::HttpStatus { status: 503, .. })
        ));
    }

    #[tokio::test]
    async fn disconnect_is_a_private_single_attempt_observation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind unused port");
        let address = listener.local_addr().expect("unused port address");
        drop(listener);
        let resolver =
            YtDlpResolver::new(config(format!("http://{address}"))).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        let error = resolver
            .resolve(&resource, &context())
            .await
            .expect_err("disconnect must fail");

        assert_eq!(error.kind(), PortErrorKind::UpstreamFailure);
        assert_eq!(
            error.attempt_observation(),
            Some(TransportAttemptObservation::Disconnect)
        );
    }

    #[tokio::test]
    async fn oversized_response_is_rejected_after_one_attempt() {
        let origin = spawn(Router::new().route("/resolve", post(oversized_wrapper))).await;
        let mut resolver_config = config(origin);
        resolver_config.maximum_response_bytes = 64;
        let resolver = YtDlpResolver::new(resolver_config).expect("valid resolver");
        let resource =
            ResourceRef::parse("https://www.youtube.com/watch?v=abc").expect("valid resource");
        assert_eq!(
            resolver
                .resolve(&resource, &context())
                .await
                .expect_err("oversized response must fail")
                .kind(),
            PortErrorKind::ContractViolation
        );
    }

    #[tokio::test]
    async fn exact_resource_host_policy_rejects_suffix_before_transport() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let origin = spawn(
            Router::new()
                .route("/resolve", post(unavailable_wrapper))
                .with_state(attempts.clone()),
        )
        .await;
        let resolver = YtDlpResolver::new(config(origin)).expect("valid resolver");
        let resource = ResourceRef::parse("https://www.youtube.com.evil.test/watch?v=abc")
            .expect("syntactically valid resource");
        let error = resolver
            .resolve(&resource, &context())
            .await
            .expect_err("suffix host must not match");

        assert_eq!(error.kind(), PortErrorKind::NotFound);
        assert_eq!(attempts.load(Ordering::SeqCst), 0);
    }
}
