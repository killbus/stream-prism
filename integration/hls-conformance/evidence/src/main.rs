use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use stream_prism::deployment::{parse_deployment, Environment, TrustedArtifactBundle};
use stream_prism::domain::{
    DeliveryRequirements, Effect, EffectSet, EvidenceMethod, RequirementLevel, StreamKind,
};
use stream_prism::ports::{PortErrorKind, PortKind};
use stream_prism::registry::{
    CapabilityDefinition, CapabilityKey, ConformanceRecord, DefinitionProvenance, DescriptorCommon,
    EntailmentRule, HostingKind, ImplementationDescriptor, PresentDescriptor,
    PresentGuaranteeBasis, PresentInputContract, ProducedGuarantees, RecordTrustProof,
    RenderDescriptor, ResolveDescriptor, SourceFactRequirements, SourceLifetimeRequirement,
    StableLifetimeClaim,
};

const RPC_SCHEMA: &str = "sha256:4cd4aec93627442b5fabe3c255ce2e1f7cd9e4c48e9c28627b2e222da8e1e7e7";
const COMMON_SCHEMA: &str =
    "sha256:f38171cdd9b1f28085fe916f190d681c1cfcb3f2c35989eb43d8692fab4c1d7b";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = arguments()?;
    require_sha(&arguments["candidate-sha"])?;
    let output = PathBuf::from(&arguments["output"]);
    fs::create_dir_all(&output)?;
    let candidate_sha = &arguments["candidate-sha"];
    let revision = format!("0.2.0+git.{candidate_sha}");
    let core_digest = file_digest(Path::new(&arguments["core-artifact"]))?;
    let presenter_digest = file_digest(Path::new(&arguments["presenter-artifact"]))?;
    let suite_digest = checked_digest(&arguments["suite-digest"])?;
    let report_digest = checked_digest(&arguments["report-digest"])?;
    let presenter_origin = origin(&arguments["service-origin"])?;
    let _core_origin = origin(&arguments["core-origin"])?;

    let all_errors = BTreeSet::from([
        PortErrorKind::InvalidInput,
        PortErrorKind::NotFound,
        PortErrorKind::NoMatchingImplementation,
        PortErrorKind::RequirementsUnsatisfied,
        PortErrorKind::Expired,
        PortErrorKind::UnauthorizedUpstream,
        PortErrorKind::EffectDenied,
        PortErrorKind::Overloaded,
        PortErrorKind::Unavailable,
        PortErrorKind::UpstreamFailure,
        PortErrorKind::DeadlineExceeded,
        PortErrorKind::ContractViolation,
        PortErrorKind::Misconfigured,
    ]);
    let resolver_definition = definition(
        "media.resolve.yt-dlp",
        PortKind::Resolve,
        EffectSet::from_effects([Effect::Network]),
        "yt-dlp-fixture.v1",
        &suite_digest,
        &all_errors,
    );
    let presenter_definition = definition(
        "media.presentation.hls.vod",
        PortKind::Present,
        EffectSet::from_effects([
            Effect::Network,
            Effect::Compute,
            Effect::Storage,
            Effect::Secret,
        ]),
        "hls-vod.v1",
        &suite_digest,
        &all_errors,
    );
    let renderer_definition = definition(
        "media.render.safe",
        PortKind::Render,
        EffectSet::none(),
        "safe-render.v1",
        &suite_digest,
        &all_errors,
    );

    let resolver = ImplementationDescriptor::Resolve(ResolveDescriptor {
        common: common(
            "resolver.yt-dlp-reference",
            &revision,
            &core_digest,
            &resolver_definition,
            EffectSet::from_effects([Effect::Network]),
            HostingKind::Builtin,
        ),
        accepted_resource_schemes: BTreeSet::from(["http".into(), "https".into()]),
        produced_evidence_methods: BTreeSet::from([EvidenceMethod::WrapperContract]),
    });
    let presenter = ImplementationDescriptor::Present(PresentDescriptor {
        common: common(
            "presenter.reference.hls",
            &revision,
            &presenter_digest,
            &presenter_definition,
            EffectSet::from_effects([
                Effect::Network,
                Effect::Compute,
                Effect::Storage,
                Effect::Secret,
            ]),
            HostingKind::Rpc,
        ),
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
            stable_lifetime: StableLifetimeClaim::AtLeastSeconds(7200),
        }),
    });
    let renderer = ImplementationDescriptor::Render(RenderDescriptor {
        common: common(
            "renderer.safe-reference",
            &revision,
            &core_digest,
            &renderer_definition,
            EffectSet::none(),
            HostingKind::Builtin,
        ),
        accepted_media_types: BTreeSet::from(["application/vnd.apple.mpegurl".into()]),
        delivery_kinds: BTreeSet::from([
            DeliveryRequirements::MetadataJson,
            DeliveryRequirements::TemporaryRedirect,
        ]),
    });

    let (resolver, resolver_record) = bind_record(&resolver_definition, resolver);
    let (presenter, presenter_record) = bind_record(&presenter_definition, presenter);
    let (renderer, renderer_record) = bind_record(&renderer_definition, renderer);
    let definitions = vec![
        resolver_definition,
        presenter_definition,
        renderer_definition,
    ];
    let records = vec![resolver_record, presenter_record.clone(), renderer_record];
    let bundle = TrustedArtifactBundle {
        version: "stream-prism-trust/1".into(),
        definitions: definitions.clone(),
        descriptors: vec![resolver, presenter, renderer],
        conformance_records: records.clone(),
    };
    let bundle_bytes = serde_json::to_vec_pretty(&bundle)?;
    fs::write(output.join("trusted-capabilities.json"), &bundle_bytes)?;
    fs::write(
        output.join("conformance-record.json"),
        serde_json::to_vec_pretty(&presenter_record)?,
    )?;
    let identity = serde_json::json!({
        "protocol": "present-rpc/2",
        "port": "media.present/1",
        "schema_fingerprint": RPC_SCHEMA,
        "implementation_id": "presenter.reference.hls",
        "implementation_revision": revision.clone(),
        "artifact_digest": presenter_digest.clone(),
        "conformance_record_digest": presenter_record.record_digest.clone(),
    });
    fs::write(
        output.join("presenter-identity.json"),
        serde_json::to_vec_pretty(&identity)?,
    )?;

    let definitions_yaml = definitions
        .iter()
        .map(|value| format!("    - \"{}\"", value.definition_digest))
        .collect::<Vec<_>>()
        .join("\n");
    let records_yaml = records
        .iter()
        .map(|value| format!("    - \"{}\"", value.record_digest))
        .collect::<Vec<_>>()
        .join("\n");
    let config = format!(
        r#"version: "2"
limits:
  total_deadline_ms: 30000
  attempts: 3
  global_inflight: 8
  retry_base_delay_ms: 100
  retry_max_delay_ms: 1000
  retry_after_cap_ms: 2000
trust:
  artifact_bundle: "trusted-capabilities.json"
  definition_digests:
{definitions_yaml}
  conformance_record_digests:
{records_yaml}
policies:
  allowed_playback_origins: ["{presenter_origin}"]
bindings:
  - implementation_id: "resolver.yt-dlp-reference"
    revision: "{revision}"
    hosting:
      kind: builtin
      entrypoint: "resolver.yt-dlp-http.v1"
      config:
        wrapper_origin: "{presenter_origin}"
        action_path: "/fixture/resolve"
        allowed_resource_hosts: ["fixture.invalid"]
        allowed_source_origins: ["{presenter_origin}"]
        allowed_source_host_suffixes: []
        allowed_source_headers: []
        maximum_response_bytes: 2097152
    effects: [network]
    admission: {{ inflight: 2, queue: 2 }}
    circuit: {{ failure_threshold: 3, open_duration_ms: 1000 }}
  - implementation_id: "presenter.reference.hls"
    revision: "{revision}"
    hosting: {{ kind: rpc, endpoint_origin: "{presenter_origin}" }}
    secret_ref: "env://PREFLIGHT_PRESENTER_TOKEN"
    effects: [network, compute, storage, secret]
    admission: {{ inflight: 1, queue: 2 }}
    circuit: {{ failure_threshold: 3, open_duration_ms: 1000 }}
  - implementation_id: "renderer.safe-reference"
    revision: "{revision}"
    hosting: {{ kind: builtin, entrypoint: "renderer.safe.v1" }}
    effects: []
    admission: {{ inflight: 2, queue: 2 }}
    circuit: {{ failure_threshold: 3, open_duration_ms: 1000 }}
presets:
  - name: "media-server"
    ordered_implementations: ["presenter.reference.hls"]
    requirements:
      accepted_media_types: ["application/vnd.apple.mpegurl"]
      finite: required
      random_access: required
      reconnect: required
      minimum_lifetime_seconds: 3600
default_play_preset: "media-server"
"#
    );
    fs::write(output.join("deployment.yaml"), config.as_bytes())?;
    let environment = FixedEnvironment(BTreeMap::from([(
        "PREFLIGHT_PRESENTER_TOKEN".into(),
        "preflight-only-token".into(),
    )]));
    parse_deployment(config.as_bytes(), &bundle_bytes, &environment)?;

    let manifest = serde_json::json!({
        "schema": "stream-prism-preflight-manifest/1",
        "candidate_sha": candidate_sha,
        "core_artifact_digest": core_digest,
        "presenter_artifact_digest": presenter_digest,
        "conformance_suite_digest": suite_digest,
        "conformance_report_digest": report_digest,
        "conformance_record_digest": presenter_record.record_digest.clone(),
        "trusted_bundle_digest": bytes_digest(&bundle_bytes),
    });
    fs::write(
        output.join("preflight-manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    println!("{}", serde_json::to_string(&manifest)?);
    Ok(())
}

fn definition(
    contract_id: &str,
    port: PortKind,
    effects: EffectSet,
    suite_id: &str,
    suite_digest: &str,
    errors: &BTreeSet<PortErrorKind>,
) -> CapabilityDefinition {
    let mut definition = CapabilityDefinition {
        definition_digest: empty_digest(),
        provenance: DefinitionProvenance::OperatorTrustStore,
        key: CapabilityKey {
            contract_id: contract_id.into(),
            major: 1,
        },
        port,
        input_schema_fingerprint: if port == PortKind::Present {
            RPC_SCHEMA
        } else {
            COMMON_SCHEMA
        }
        .into(),
        output_schema_fingerprint: if port == PortKind::Present {
            RPC_SCHEMA
        } else {
            COMMON_SCHEMA
        }
        .into(),
        requirements_schema_fingerprint: COMMON_SCHEMA.into(),
        guarantees_schema_fingerprint: COMMON_SCHEMA.into(),
        entailment_rule: EntailmentRule::PositiveRequirementsV1,
        permitted_effects: effects,
        error_contract: errors.clone(),
        conformance_suite_id: suite_id.into(),
        conformance_suite_digest: suite_digest.into(),
    };
    definition.seal_content_digest();
    definition
}

fn common(
    implementation_id: &str,
    revision: &str,
    artifact_digest: &str,
    definition: &CapabilityDefinition,
    effects: EffectSet,
    hosting: HostingKind,
) -> DescriptorCommon {
    DescriptorCommon {
        implementation_id: implementation_id.into(),
        revision: revision.into(),
        artifact_digest: artifact_digest.into(),
        capability: definition.key.clone(),
        definition_digest: definition.definition_digest.clone(),
        input_schema_fingerprint: definition.input_schema_fingerprint.clone(),
        output_schema_fingerprint: definition.output_schema_fingerprint.clone(),
        required_effects: effects,
        hosting,
        conformance_record_digest: empty_digest(),
    }
}

fn bind_record(
    definition: &CapabilityDefinition,
    mut descriptor: ImplementationDescriptor,
) -> (ImplementationDescriptor, ConformanceRecord) {
    let common = descriptor.common();
    let mut record = ConformanceRecord {
        record_digest: empty_digest(),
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
        conformance_suite_id: definition.conformance_suite_id.clone(),
        conformance_suite_digest: definition.conformance_suite_digest.clone(),
        trust_proof: RecordTrustProof::Allowlisted,
    };
    record.seal_content_digest();
    match &mut descriptor {
        ImplementationDescriptor::Resolve(value) => {
            value.common.conformance_record_digest = record.record_digest.clone()
        }
        ImplementationDescriptor::Present(value) => {
            value.common.conformance_record_digest = record.record_digest.clone()
        }
        ImplementationDescriptor::Render(value) => {
            value.common.conformance_record_digest = record.record_digest.clone()
        }
    }
    (descriptor, record)
}

fn arguments() -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let mut values = BTreeMap::new();
    let mut arguments = env::args().skip(1);
    while let Some(flag) = arguments.next() {
        let name = flag
            .strip_prefix("--")
            .ok_or("arguments must use --name value")?;
        let value = arguments.next().ok_or("argument value is missing")?;
        if values.insert(name.into(), value).is_some() {
            return Err("duplicate argument".into());
        }
    }
    for name in [
        "candidate-sha",
        "core-artifact",
        "presenter-artifact",
        "suite-digest",
        "report-digest",
        "service-origin",
        "core-origin",
        "output",
    ] {
        if !values.contains_key(name) {
            return Err(format!("--{name} is required").into());
        }
    }
    Ok(values)
}

fn require_sha(value: &str) -> Result<(), Box<dyn std::error::Error>> {
    if value.len() != 40
        || !value
            .bytes()
            .all(|value| value.is_ascii_hexdigit() && !value.is_ascii_uppercase())
    {
        return Err("candidate SHA must be a full lowercase Git commit".into());
    }
    Ok(())
}

fn checked_digest(value: &str) -> Result<String, Box<dyn std::error::Error>> {
    let hex = value
        .strip_prefix("sha256:")
        .ok_or("digest must use sha256")?;
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|value| value.is_ascii_hexdigit() && !value.is_ascii_uppercase())
    {
        return Err("invalid SHA-256 digest".into());
    }
    Ok(value.into())
}

fn origin(value: &str) -> Result<String, Box<dyn std::error::Error>> {
    if !value.starts_with("http://127.0.0.1:") || value.ends_with('/') {
        return Err("preflight origins must be exact loopback HTTP origins".into());
    }
    Ok(value.into())
}

fn file_digest(path: &Path) -> Result<String, Box<dyn std::error::Error>> {
    bytes_digest_result(&fs::read(path)?)
}

fn bytes_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn bytes_digest_result(bytes: &[u8]) -> Result<String, Box<dyn std::error::Error>> {
    Ok(bytes_digest(bytes))
}

fn empty_digest() -> String {
    format!("sha256:{}", "0".repeat(64))
}

struct FixedEnvironment(BTreeMap<String, String>);

impl Environment for FixedEnvironment {
    fn get(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}
