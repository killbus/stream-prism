use std::fmt;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use async_trait::async_trait;
use chrono::Utc;
use sha2::{Digest, Sha256};

use crate::admission::AdmissionCoordinator;
use crate::deployment::{BuiltinRuntimeConfig, Readiness, ReadyDeployment, RuntimeHosting};
use crate::domain::{
    CancellationToken, Delivery, DeliveryRequirements, EffectSet, IdempotencySeed,
    PresentationRequirements, RequestContext, RequestVault, ResourceRef,
};
use crate::ports::{PortError, PortErrorKind, PortKind, Present, Render, Resolve};
use crate::presenter::DirectPresenter;
use crate::registry::{DescriptorKey, SealedPresentInvocation};
use crate::renderer::SafeRenderer;
use crate::resolver::YtDlpResolver;
use crate::routes::ApiService;
use crate::service::{
    CircuitManager, OperationalService, PipelineService, PresentInvocationFactory, ServiceError,
};
use crate::telemetry::Telemetry;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeBuildError {
    pub path: &'static str,
    pub message: &'static str,
}

impl fmt::Display for RuntimeBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for RuntimeBuildError {}

pub struct ProductionApiService {
    ready: Arc<ReadyDeployment>,
    pipeline: PipelineService,
    telemetry: Arc<Telemetry>,
    default_play_preset: String,
    request_effects: EffectSet,
    request_sequence: AtomicU64,
}

struct SnapshotPresenterFactory {
    ready: Arc<ReadyDeployment>,
}

impl PresentInvocationFactory for SnapshotPresenterFactory {
    fn bind(
        &self,
        descriptor: &DescriptorKey,
        invocation: SealedPresentInvocation,
    ) -> Result<Arc<dyn Present>, PortError> {
        let binding = self
            .ready
            .deployment()
            .bindings
            .get(&descriptor.implementation_id)
            .filter(|binding| binding.descriptor == *descriptor)
            .ok_or_else(|| PortError::new(PortErrorKind::Misconfigured))?;
        match &binding.hosting {
            RuntimeHosting::Rpc { .. } => self
                .ready
                .rpc_presenter(descriptor)
                .ok_or_else(|| PortError::new(PortErrorKind::Misconfigured))?
                .bind(invocation)
                .map(|presenter| Arc::new(presenter) as Arc<dyn Present>)
                .map_err(|_| PortError::new(PortErrorKind::Misconfigured)),
            RuntimeHosting::Builtin { .. } => DirectPresenter::bind_from_snapshot(
                self.ready.registry(),
                descriptor,
                self.ready.deployment().allowed_playback_origins.clone(),
                invocation,
            )
            .map(|presenter| Arc::new(presenter) as Arc<dyn Present>)
            .map_err(|_| PortError::new(PortErrorKind::Misconfigured)),
        }
    }
}

impl ProductionApiService {
    pub fn from_ready(ready: ReadyDeployment) -> Result<Arc<Self>, RuntimeBuildError> {
        let ready = Arc::new(ready);
        let deployment = ready.deployment();
        let mut resolver_keys = Vec::new();
        let mut renderer_keys = Vec::new();
        for binding in deployment.bindings.values() {
            let descriptor =
                ready
                    .registry()
                    .descriptor(&binding.descriptor)
                    .ok_or(RuntimeBuildError {
                        path: "bindings",
                        message: "trusted descriptor is missing from the ready snapshot",
                    })?;
            match descriptor.port() {
                PortKind::Resolve => resolver_keys.push(binding.descriptor.clone()),
                PortKind::Present => {}
                PortKind::Render => renderer_keys.push(binding.descriptor.clone()),
            }
        }
        let [resolver_descriptor] = resolver_keys.as_slice() else {
            return Err(RuntimeBuildError {
                path: "bindings",
                message: "exactly one enabled Resolve binding is required",
            });
        };
        let [renderer_descriptor] = renderer_keys.as_slice() else {
            return Err(RuntimeBuildError {
                path: "bindings",
                message: "exactly one enabled Render binding is required",
            });
        };

        let resolver_binding = deployment
            .bindings
            .get(&resolver_descriptor.implementation_id)
            .ok_or(RuntimeBuildError {
                path: "bindings",
                message: "Resolve binding is missing",
            })?;
        let RuntimeHosting::Builtin { .. } = &resolver_binding.hosting else {
            return Err(RuntimeBuildError {
                path: "bindings",
                message: "v0.2 Resolve must use a builtin binding",
            });
        };
        let Some(BuiltinRuntimeConfig::YtDlpHttp(runtime)) = &resolver_binding.builtin_config
        else {
            return Err(RuntimeBuildError {
                path: "bindings.hosting.config",
                message: "Resolve requires its yt-dlp builtin runtime config",
            });
        };
        let wrapper_authorization = resolver_binding
            .secret_ref
            .as_deref()
            .map(|secret_ref| deployment.secrets.wrapper_authorization(secret_ref))
            .transpose()
            .map_err(|_| RuntimeBuildError {
                path: "bindings.secret_ref",
                message: "Resolve secret cannot be materialized",
            })?;
        let resolver = YtDlpResolver::from_snapshot(
            ready.registry(),
            resolver_descriptor,
            runtime.wrapper_origin.clone(),
            runtime.action_path.clone(),
            runtime.allowed_resource_hosts.clone(),
            runtime.allowed_source_origins.clone(),
            runtime.allowed_source_host_suffixes.clone(),
            runtime.allowed_source_headers.clone(),
            runtime.maximum_response_bytes,
            wrapper_authorization,
        )
        .map_err(|_| RuntimeBuildError {
            path: "bindings.hosting.config",
            message: "Resolve runtime config does not match its trusted descriptor",
        })?;
        let renderer = SafeRenderer::from_snapshot(
            ready.registry(),
            renderer_descriptor,
            deployment.allowed_playback_origins.clone(),
        )
        .map_err(|_| RuntimeBuildError {
            path: "bindings",
            message: "Render binding does not match the safe builtin renderer",
        })?;

        let telemetry = Arc::new(Telemetry::default());
        let admission = AdmissionCoordinator::new(
            deployment.limits.global_inflight,
            deployment
                .bindings
                .iter()
                .map(|(id, binding)| (id.clone(), binding.admission)),
        )
        .map_err(|_| RuntimeBuildError {
            path: "bindings.admission",
            message: "admission limits are invalid",
        })?;
        let circuits = CircuitManager::new(
            ready.availability(),
            telemetry.clone(),
            deployment
                .bindings
                .values()
                .map(|binding| (binding.descriptor.clone(), binding.circuit)),
        );
        let operations = OperationalService::new(
            deployment.limits.clone(),
            admission,
            circuits,
            telemetry.clone(),
        );
        let request_effects = EffectSet::from_effects(
            deployment
                .bindings
                .values()
                .flat_map(|binding| binding.effects.iter()),
        );
        let pipeline = PipelineService::new(
            Arc::new(ready.registry().clone()),
            ready.availability(),
            resolver_descriptor.clone(),
            Arc::new(resolver) as Arc<dyn Resolve>,
            Arc::new(SnapshotPresenterFactory {
                ready: ready.clone(),
            }),
            renderer_descriptor.clone(),
            Arc::new(renderer) as Arc<dyn Render>,
            operations,
            telemetry.clone(),
        );
        Ok(Arc::new(Self {
            default_play_preset: deployment.default_play_preset.clone(),
            ready,
            pipeline,
            telemetry,
            request_effects,
            request_sequence: AtomicU64::new(1),
        }))
    }

    fn request_context(&self) -> RequestContext {
        let sequence = self.request_sequence.fetch_add(1, Ordering::Relaxed);
        let now = Utc::now();
        let mut seed = Sha256::new();
        seed.update(sequence.to_be_bytes());
        seed.update(now.timestamp_nanos_opt().unwrap_or_default().to_be_bytes());
        seed.update(self.ready.registry().generation().as_str().as_bytes());
        let seed: [u8; 32] = seed.finalize().into();
        let mut auth_scope = Sha256::new();
        auth_scope.update(b"anonymous-request-scope/1");
        auth_scope.update(seed);
        let availability = self.ready.availability().snapshot();
        RequestContext {
            correlation_token: format!("request-{sequence}"),
            idempotency_seed: IdempotencySeed::from_bytes(seed),
            deadline: now
                + chrono::Duration::milliseconds(
                    self.ready.deployment().limits.total_deadline_ms as i64,
                ),
            cancellation: CancellationToken::default(),
            auth_scope_digest: format!("sha256:{:x}", auth_scope.finalize()),
            effect_grants: self.request_effects.clone(),
            registry_generation: self.ready.registry().generation().clone(),
            availability_generation: availability.generation(),
            vault: RequestVault::new(),
        }
    }
}

#[async_trait]
impl ApiService for ProductionApiService {
    fn default_play_preset(&self) -> &str {
        &self.default_play_preset
    }

    fn readiness(&self) -> Readiness {
        self.ready.readiness()
    }

    fn metrics(&self) -> String {
        self.telemetry.scrape()
    }

    async fn present(
        &self,
        resource: ResourceRef,
        preset: String,
        requirements: Option<PresentationRequirements>,
        delivery: DeliveryRequirements,
    ) -> Result<Delivery, ServiceError> {
        self.pipeline
            .present(
                &resource,
                &preset,
                requirements.as_ref(),
                delivery,
                self.request_context(),
            )
            .await
    }
}
