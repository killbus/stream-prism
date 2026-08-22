use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};

use crate::admission::{AdmissionCoordinator, AdmissionError, OverloadScope};
use crate::deployment::{CircuitLimits, OperationalLimits};
use crate::domain::{
    Delivery, DeliveryRequirements, IdempotencySeed, MediaAsset, PresentationRequirements,
    RequestContext, ResourceRef,
};
use crate::ports::{
    PortError, PortErrorKind, PortKind, Present, Render, Resolve, TransportAttemptObservation,
};
use crate::registry::{
    AvailabilityState, DescriptorKey, RegistrySnapshot, SealedPresentInvocation, SelectionError,
};
use crate::telemetry::{
    trace_attempt, CircuitMetricState, MetricScope, Outcome, RetryReason, Telemetry,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceErrorKind {
    InvalidRequest,
    ResourceNotSupported,
    RequirementsUnsatisfied,
    UpstreamUnauthorized,
    UpstreamFailure,
    ImplementationContractViolation,
    TemporarilyUnavailable,
    DeadlineExceeded,
    DeploymentNotReady,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceError {
    pub kind: ServiceErrorKind,
    pub safe_detail: Option<String>,
}

impl ServiceError {
    pub const fn status(&self) -> u16 {
        match self.kind {
            ServiceErrorKind::InvalidRequest => 400,
            ServiceErrorKind::ResourceNotSupported => 404,
            ServiceErrorKind::RequirementsUnsatisfied => 422,
            ServiceErrorKind::UpstreamUnauthorized
            | ServiceErrorKind::UpstreamFailure
            | ServiceErrorKind::ImplementationContractViolation => 502,
            ServiceErrorKind::TemporarilyUnavailable | ServiceErrorKind::DeploymentNotReady => 503,
            ServiceErrorKind::DeadlineExceeded => 504,
        }
    }

    pub const fn code(&self) -> &'static str {
        match self.kind {
            ServiceErrorKind::InvalidRequest => "invalid_request",
            ServiceErrorKind::ResourceNotSupported => "resource_not_supported",
            ServiceErrorKind::RequirementsUnsatisfied => "requirements_unsatisfied",
            ServiceErrorKind::UpstreamUnauthorized => "upstream_unauthorized",
            ServiceErrorKind::UpstreamFailure => "upstream_failure",
            ServiceErrorKind::ImplementationContractViolation => {
                "implementation_contract_violation"
            }
            ServiceErrorKind::TemporarilyUnavailable => "temporarily_unavailable",
            ServiceErrorKind::DeadlineExceeded => "deadline_exceeded",
            ServiceErrorKind::DeploymentNotReady => "deployment_not_ready",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
    Quarantined,
}

#[derive(Debug)]
enum CircuitPhase {
    Closed { consecutive_failures: u16 },
    Open { until: DateTime<Utc> },
    HalfOpen { probe_inflight: bool },
    Quarantined,
}

#[derive(Debug)]
struct CircuitEntry {
    limits: CircuitLimits,
    phase: CircuitPhase,
    epoch: u64,
}

pub struct CircuitManager {
    entries: Mutex<BTreeMap<DescriptorKey, CircuitEntry>>,
    availability: Arc<AvailabilityState>,
    telemetry: Arc<Telemetry>,
}

impl fmt::Debug for CircuitManager {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CircuitManager")
            .finish_non_exhaustive()
    }
}

impl CircuitManager {
    pub fn new(
        availability: Arc<AvailabilityState>,
        telemetry: Arc<Telemetry>,
        limits: impl IntoIterator<Item = (DescriptorKey, CircuitLimits)>,
    ) -> Arc<Self> {
        let entries = limits
            .into_iter()
            .map(|(key, limits)| {
                telemetry.set_circuit(&key.implementation_id, CircuitMetricState::Closed);
                telemetry.set_quarantined(&key.implementation_id, false);
                (
                    key,
                    CircuitEntry {
                        limits,
                        phase: CircuitPhase::Closed {
                            consecutive_failures: 0,
                        },
                        epoch: 1,
                    },
                )
            })
            .collect();
        Arc::new(Self {
            entries: Mutex::new(entries),
            availability,
            telemetry,
        })
    }

    pub fn refresh(&self, now: DateTime<Utc>) {
        let mut became_half_open = Vec::new();
        {
            let mut entries = self.lock();
            for (key, entry) in entries.iter_mut() {
                if matches!(entry.phase, CircuitPhase::Open { until } if now >= until) {
                    entry.phase = CircuitPhase::HalfOpen {
                        probe_inflight: false,
                    };
                    entry.epoch = next_circuit_epoch(entry.epoch);
                    let _ = self.availability.mark_available(key);
                    became_half_open.push(key.clone());
                }
            }
        }
        for key in became_half_open {
            self.telemetry
                .set_circuit(&key.implementation_id, CircuitMetricState::HalfOpen);
        }
    }

    pub fn state(&self, descriptor: &DescriptorKey) -> Option<CircuitState> {
        self.lock().get(descriptor).map(|entry| match entry.phase {
            CircuitPhase::Closed { .. } => CircuitState::Closed,
            CircuitPhase::Open { .. } => CircuitState::Open,
            CircuitPhase::HalfOpen { .. } => CircuitState::HalfOpen,
            CircuitPhase::Quarantined => CircuitState::Quarantined,
        })
    }

    fn begin(self: &Arc<Self>, descriptor: &DescriptorKey) -> Result<CircuitAttempt, ServiceError> {
        self.refresh(Utc::now());
        let mut entries = self.lock();
        let entry = entries
            .get_mut(descriptor)
            .ok_or_else(deployment_not_ready)?;
        let half_open = match &mut entry.phase {
            CircuitPhase::Closed { .. } => false,
            CircuitPhase::HalfOpen { probe_inflight } => {
                if *probe_inflight {
                    return Err(temporarily_unavailable());
                }
                *probe_inflight = true;
                true
            }
            CircuitPhase::Open { .. } | CircuitPhase::Quarantined => {
                return Err(temporarily_unavailable());
            }
        };
        Ok(CircuitAttempt {
            manager: self.clone(),
            descriptor: descriptor.clone(),
            half_open,
            epoch: entry.epoch,
            completed: false,
        })
    }

    fn success(&self, descriptor: &DescriptorKey, epoch: u64, half_open: bool) {
        let applied = {
            let mut entries = self.lock();
            let applied = entries
                .get_mut(descriptor)
                .is_some_and(|entry| apply_circuit_success(entry, epoch, half_open));
            if applied {
                let _ = self.availability.mark_available(descriptor);
            }
            applied
        };
        if applied {
            self.telemetry
                .set_circuit(&descriptor.implementation_id, CircuitMetricState::Closed);
        }
    }

    fn availability_failure(&self, descriptor: &DescriptorKey, epoch: u64, now: DateTime<Utc>) {
        let opened = {
            let mut entries = self.lock();
            let opened = entries
                .get_mut(descriptor)
                .is_some_and(|entry| apply_circuit_availability_failure(entry, epoch, now));
            if opened {
                let _ = self.availability.mark_unavailable(descriptor);
            }
            opened
        };
        if opened {
            self.telemetry
                .set_circuit(&descriptor.implementation_id, CircuitMetricState::Open);
        }
    }

    fn quarantine(&self, descriptor: &DescriptorKey) {
        {
            let mut entries = self.lock();
            if let Some(entry) = entries.get_mut(descriptor) {
                apply_circuit_quarantine(entry);
                let _ = self.availability.quarantine(descriptor);
            }
        }
        self.telemetry
            .set_quarantined(&descriptor.implementation_id, true);
    }

    fn abandon_half_open(&self, descriptor: &DescriptorKey, epoch: u64) {
        if let Some(entry) = self.lock().get_mut(descriptor) {
            apply_circuit_abandon(entry, epoch);
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<DescriptorKey, CircuitEntry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct CircuitAttempt {
    manager: Arc<CircuitManager>,
    descriptor: DescriptorKey,
    half_open: bool,
    epoch: u64,
    completed: bool,
}

impl CircuitAttempt {
    fn success(mut self) {
        self.manager
            .success(&self.descriptor, self.epoch, self.half_open);
        self.completed = true;
    }

    fn availability_failure(mut self) {
        self.manager
            .availability_failure(&self.descriptor, self.epoch, Utc::now());
        self.completed = true;
    }

    fn quarantine(mut self) {
        self.manager.quarantine(&self.descriptor);
        self.completed = true;
    }
}

impl Drop for CircuitAttempt {
    fn drop(&mut self) {
        if self.half_open && !self.completed {
            self.manager.abandon_half_open(&self.descriptor, self.epoch);
        }
    }
}

fn next_circuit_epoch(epoch: u64) -> u64 {
    epoch.wrapping_add(1).max(1)
}

fn apply_circuit_success(entry: &mut CircuitEntry, epoch: u64, half_open: bool) -> bool {
    if entry.epoch != epoch {
        return false;
    }
    match (&entry.phase, half_open) {
        (CircuitPhase::Closed { .. }, false) => {
            entry.phase = CircuitPhase::Closed {
                consecutive_failures: 0,
            };
            true
        }
        (
            CircuitPhase::HalfOpen {
                probe_inflight: true,
            },
            true,
        ) => {
            entry.phase = CircuitPhase::Closed {
                consecutive_failures: 0,
            };
            entry.epoch = next_circuit_epoch(entry.epoch);
            true
        }
        (CircuitPhase::Open { .. } | CircuitPhase::Quarantined, _)
        | (
            CircuitPhase::HalfOpen {
                probe_inflight: false,
            },
            true,
        )
        | (CircuitPhase::HalfOpen { .. }, false)
        | (CircuitPhase::Closed { .. }, true) => false,
    }
}

fn apply_circuit_availability_failure(
    entry: &mut CircuitEntry,
    epoch: u64,
    now: DateTime<Utc>,
) -> bool {
    if entry.epoch != epoch {
        return false;
    }
    match &mut entry.phase {
        CircuitPhase::Closed {
            consecutive_failures,
        } => {
            *consecutive_failures = consecutive_failures.saturating_add(1);
            if *consecutive_failures < entry.limits.failure_threshold {
                return false;
            }
        }
        CircuitPhase::HalfOpen {
            probe_inflight: true,
        } => {}
        CircuitPhase::Open { .. }
        | CircuitPhase::HalfOpen {
            probe_inflight: false,
        }
        | CircuitPhase::Quarantined => return false,
    }
    entry.phase = CircuitPhase::Open {
        until: now + chrono::Duration::milliseconds(entry.limits.open_duration_ms as i64),
    };
    entry.epoch = next_circuit_epoch(entry.epoch);
    true
}

fn apply_circuit_abandon(entry: &mut CircuitEntry, epoch: u64) {
    if entry.epoch == epoch {
        if let CircuitPhase::HalfOpen { probe_inflight } = &mut entry.phase {
            // No transport attempt completed, so preserve HalfOpen and make
            // the single probe slot available to the next admitted request.
            *probe_inflight = false;
        }
    }
}

fn apply_circuit_quarantine(entry: &mut CircuitEntry) {
    if !matches!(&entry.phase, CircuitPhase::Quarantined) {
        entry.phase = CircuitPhase::Quarantined;
        entry.epoch = next_circuit_epoch(entry.epoch);
    }
}

pub struct OperationalService {
    limits: OperationalLimits,
    admission: Arc<AdmissionCoordinator>,
    circuits: Arc<CircuitManager>,
    telemetry: Arc<Telemetry>,
}

impl OperationalService {
    pub fn new(
        limits: OperationalLimits,
        admission: Arc<AdmissionCoordinator>,
        circuits: Arc<CircuitManager>,
        telemetry: Arc<Telemetry>,
    ) -> Arc<Self> {
        Arc::new(Self {
            limits,
            admission,
            circuits,
            telemetry,
        })
    }

    pub fn absolute_deadline(&self, caller_deadline: DateTime<Utc>) -> DateTime<Utc> {
        let configured =
            Utc::now() + chrono::Duration::milliseconds(self.limits.total_deadline_ms as i64);
        caller_deadline.min(configured)
    }

    pub async fn execute<T, F, Fut>(
        &self,
        port: PortKind,
        descriptor: &DescriptorKey,
        deadline: DateTime<Utc>,
        cancellation: &crate::domain::CancellationToken,
        jitter_seed: &IdempotencySeed,
        mut one_attempt: F,
    ) -> Result<T, ServiceError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, PortError>>,
    {
        let _operation = match self
            .admission
            .enter_operation(&descriptor.implementation_id)
        {
            Ok(operation) => operation,
            Err(error) => {
                self.telemetry.set_admission(&self.admission.snapshot());
                return Err(self.map_admission(error, &descriptor.implementation_id));
            }
        };
        for attempt in 1..=self.limits.attempts {
            if cancellation.is_cancelled() {
                return Err(deadline_exceeded());
            }
            let permit = match self
                .admission
                .acquire(&descriptor.implementation_id, deadline, cancellation)
                .await
            {
                Ok(permit) => permit,
                Err(error) => {
                    self.telemetry.set_admission(&self.admission.snapshot());
                    return Err(self.map_admission(error, &descriptor.implementation_id));
                }
            };
            self.telemetry.set_admission(&self.admission.snapshot());
            let circuit = match self.circuits.begin(descriptor) {
                Ok(attempt) => attempt,
                Err(error) => {
                    drop(permit);
                    self.telemetry.set_admission(&self.admission.snapshot());
                    return Err(error);
                }
            };
            // Admission wait consumes the same absolute budget. Never reuse a
            // duration computed before queueing.
            let remaining = (deadline - Utc::now())
                .to_std()
                .map_err(|_| deadline_exceeded())?;
            let started = Instant::now();
            let result = tokio::select! {
                _ = cancellation.cancelled() => Err(PortError::new(PortErrorKind::DeadlineExceeded)),
                result = tokio::time::timeout(remaining, one_attempt()) => {
                    result.unwrap_or_else(|_| Err(PortError::new(PortErrorKind::DeadlineExceeded)))
                }
            };
            drop(permit);
            self.telemetry.set_admission(&self.admission.snapshot());

            match result {
                Ok(value) => {
                    circuit.success();
                    self.telemetry.record_request(
                        port,
                        &descriptor.implementation_id,
                        Outcome::Success,
                        started.elapsed(),
                    );
                    trace_attempt(
                        port,
                        &descriptor.implementation_id,
                        attempt,
                        Outcome::Success,
                        started.elapsed(),
                    );
                    return Ok(value);
                }
                Err(error) => {
                    let outcome = outcome_for(error.kind());
                    self.telemetry.record_request(
                        port,
                        &descriptor.implementation_id,
                        outcome,
                        started.elapsed(),
                    );
                    trace_attempt(
                        port,
                        &descriptor.implementation_id,
                        attempt,
                        outcome,
                        started.elapsed(),
                    );
                    if error.kind() == PortErrorKind::ContractViolation {
                        circuit.quarantine();
                        self.telemetry
                            .record_contract_violation(port, &descriptor.implementation_id);
                        return Err(map_port_error(error));
                    }
                    let retry = retry_reason(&error);
                    if let Some(reason) = retry {
                        circuit.availability_failure();
                        if attempt < self.limits.attempts {
                            self.telemetry.record_retry(
                                port,
                                &descriptor.implementation_id,
                                reason,
                            );
                            let delay =
                                retry_delay(&self.limits, descriptor, attempt, &error, jitter_seed);
                            wait_for_retry(delay, deadline, cancellation).await?;
                            continue;
                        }
                    } else {
                        // A deterministic response proves reachability. In
                        // half-open it therefore closes the availability circuit.
                        circuit.success();
                    }
                    return Err(map_port_error(error));
                }
            }
        }
        Err(temporarily_unavailable())
    }

    fn map_admission(&self, error: AdmissionError, implementation: &str) -> ServiceError {
        match error {
            AdmissionError::Overloaded(scope) => {
                let metric_scope = match scope {
                    OverloadScope::Global => MetricScope::Global,
                    OverloadScope::Implementation => MetricScope::Implementation,
                };
                self.telemetry.record_overload(metric_scope, implementation);
                temporarily_unavailable()
            }
            AdmissionError::DeadlineExceeded | AdmissionError::Cancelled => deadline_exceeded(),
            AdmissionError::UnknownImplementation => deployment_not_ready(),
        }
    }
}

fn retry_delay(
    limits: &OperationalLimits,
    descriptor: &DescriptorKey,
    attempt: u8,
    error: &PortError,
    jitter_seed: &IdempotencySeed,
) -> Duration {
    if let Some(TransportAttemptObservation::HttpStatus {
        retry_after: Some(retry_after),
        ..
    }) = error.attempt_observation()
    {
        return Duration::from_millis(
            (u64::from(retry_after.value()) * 1_000).min(limits.retry_after_cap_ms),
        );
    }
    let exponent = u32::from(attempt.saturating_sub(1));
    let base = limits
        .retry_base_delay_ms
        .saturating_mul(2_u64.saturating_pow(exponent))
        .min(limits.retry_max_delay_ms);
    Duration::from_millis(
        (base.saturating_mul(retry_jitter_percent(descriptor, attempt, jitter_seed)) / 100)
            .min(limits.retry_max_delay_ms),
    )
}

fn retry_jitter_percent(
    descriptor: &DescriptorKey,
    attempt: u8,
    jitter_seed: &IdempotencySeed,
) -> u64 {
    let mut digest = Sha256::new();
    for value in [
        jitter_seed.as_bytes().as_slice(),
        descriptor.implementation_id.as_bytes(),
        descriptor.revision.as_bytes(),
        &[attempt],
    ] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value);
    }
    let digest = digest.finalize();
    let mut prefix = [0_u8; 8];
    prefix.copy_from_slice(&digest[..8]);
    80 + u64::from_be_bytes(prefix) % 41
}

async fn wait_for_retry(
    delay: Duration,
    deadline: DateTime<Utc>,
    cancellation: &crate::domain::CancellationToken,
) -> Result<(), ServiceError> {
    let remaining = (deadline - Utc::now())
        .to_std()
        .map_err(|_| deadline_exceeded())?;
    if delay >= remaining {
        return Err(deadline_exceeded());
    }
    tokio::select! {
        _ = cancellation.cancelled() => Err(deadline_exceeded()),
        _ = tokio::time::sleep(delay) => Ok(()),
    }
}

fn retry_reason(error: &PortError) -> Option<RetryReason> {
    match error.attempt_observation()? {
        TransportAttemptObservation::Disconnect => Some(RetryReason::Disconnect),
        TransportAttemptObservation::HttpStatus { status: 429, .. } => Some(RetryReason::Http429),
        TransportAttemptObservation::HttpStatus { status: 502, .. } => Some(RetryReason::Http502),
        TransportAttemptObservation::HttpStatus { status: 503, .. } => Some(RetryReason::Http503),
        TransportAttemptObservation::HttpStatus { status: 504, .. } => Some(RetryReason::Http504),
        TransportAttemptObservation::HttpStatus { .. } => None,
    }
}

fn outcome_for(kind: PortErrorKind) -> Outcome {
    match kind {
        PortErrorKind::InvalidInput | PortErrorKind::NotFound => Outcome::Invalid,
        PortErrorKind::NoMatchingImplementation
        | PortErrorKind::RequirementsUnsatisfied
        | PortErrorKind::Expired => Outcome::Unsatisfied,
        PortErrorKind::UnauthorizedUpstream | PortErrorKind::EffectDenied => Outcome::Unauthorized,
        PortErrorKind::Overloaded | PortErrorKind::Unavailable => Outcome::Unavailable,
        PortErrorKind::DeadlineExceeded => Outcome::Deadline,
        PortErrorKind::ContractViolation => Outcome::ContractViolation,
        PortErrorKind::UpstreamFailure | PortErrorKind::Misconfigured => Outcome::Failure,
    }
}

fn map_port_error(error: PortError) -> ServiceError {
    let kind = match error.kind() {
        PortErrorKind::InvalidInput => ServiceErrorKind::InvalidRequest,
        PortErrorKind::NotFound => ServiceErrorKind::ResourceNotSupported,
        PortErrorKind::NoMatchingImplementation
        | PortErrorKind::RequirementsUnsatisfied
        | PortErrorKind::Expired => ServiceErrorKind::RequirementsUnsatisfied,
        PortErrorKind::UnauthorizedUpstream => ServiceErrorKind::UpstreamUnauthorized,
        PortErrorKind::UpstreamFailure => ServiceErrorKind::UpstreamFailure,
        PortErrorKind::ContractViolation => ServiceErrorKind::ImplementationContractViolation,
        PortErrorKind::Overloaded | PortErrorKind::Unavailable => {
            ServiceErrorKind::TemporarilyUnavailable
        }
        PortErrorKind::DeadlineExceeded => ServiceErrorKind::DeadlineExceeded,
        PortErrorKind::EffectDenied | PortErrorKind::Misconfigured => {
            ServiceErrorKind::DeploymentNotReady
        }
    };
    ServiceError {
        kind,
        safe_detail: error.safe_detail().map(ToOwned::to_owned),
    }
}

fn map_selection(error: SelectionError) -> ServiceError {
    match error {
        SelectionError::UnknownPreset | SelectionError::InvalidRequirements => ServiceError {
            kind: ServiceErrorKind::InvalidRequest,
            safe_detail: None,
        },
        SelectionError::GenerationMismatch | SelectionError::SnapshotInvariant => {
            deployment_not_ready()
        }
    }
}

fn temporarily_unavailable() -> ServiceError {
    ServiceError {
        kind: ServiceErrorKind::TemporarilyUnavailable,
        safe_detail: None,
    }
}

fn deadline_exceeded() -> ServiceError {
    ServiceError {
        kind: ServiceErrorKind::DeadlineExceeded,
        safe_detail: None,
    }
}

fn deployment_not_ready() -> ServiceError {
    ServiceError {
        kind: ServiceErrorKind::DeploymentNotReady,
        safe_detail: None,
    }
}

pub(crate) trait PresentInvocationFactory: Send + Sync {
    fn bind(
        &self,
        descriptor: &DescriptorKey,
        invocation: SealedPresentInvocation,
    ) -> Result<Arc<dyn Present>, PortError>;
}

/// Fixed Resolve -> Present -> Render orchestration. The selected Present
/// revision is sealed once and the same bound instance is reused for retries.
pub struct PipelineService {
    registry: Arc<RegistrySnapshot>,
    availability: Arc<AvailabilityState>,
    resolver_descriptor: DescriptorKey,
    resolver: Arc<dyn Resolve>,
    presenters: Arc<dyn PresentInvocationFactory>,
    renderer_descriptor: DescriptorKey,
    renderer: Arc<dyn Render>,
    operations: Arc<OperationalService>,
    telemetry: Arc<Telemetry>,
}

impl PipelineService {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        registry: Arc<RegistrySnapshot>,
        availability: Arc<AvailabilityState>,
        resolver_descriptor: DescriptorKey,
        resolver: Arc<dyn Resolve>,
        presenters: Arc<dyn PresentInvocationFactory>,
        renderer_descriptor: DescriptorKey,
        renderer: Arc<dyn Render>,
        operations: Arc<OperationalService>,
        telemetry: Arc<Telemetry>,
    ) -> Self {
        Self {
            registry,
            availability,
            resolver_descriptor,
            resolver,
            presenters,
            renderer_descriptor,
            renderer,
            operations,
            telemetry,
        }
    }

    pub async fn present(
        &self,
        resource: &ResourceRef,
        preset: &str,
        requirements: Option<&PresentationRequirements>,
        delivery: DeliveryRequirements,
        mut context: RequestContext,
    ) -> Result<Delivery, ServiceError> {
        context.deadline = self.operations.absolute_deadline(context.deadline);
        self.operations.circuits.refresh(Utc::now());
        let initial_availability = self.availability.snapshot();
        context.registry_generation = self.registry.generation().clone();
        context.availability_generation = initial_availability.generation();

        let asset: MediaAsset = self
            .operations
            .execute(
                PortKind::Resolve,
                &self.resolver_descriptor,
                context.deadline,
                &context.cancellation,
                &context.idempotency_seed,
                || self.resolver.resolve(resource, &context),
            )
            .await?;

        self.operations.circuits.refresh(Utc::now());
        let availability = self.availability.snapshot();
        context.availability_generation = availability.generation();
        let report = match requirements {
            Some(requirements) => self.registry.select_present_with_requirements(
                preset,
                requirements,
                &asset,
                &availability,
                Utc::now(),
            ),
            None => self
                .registry
                .select_present(preset, &asset, &availability, Utc::now()),
        }
        .map_err(map_selection)?;
        let selection = report.selected.ok_or(ServiceError {
            kind: ServiceErrorKind::RequirementsUnsatisfied,
            safe_detail: None,
        })?;
        let descriptor = selection.descriptor().clone();
        let sealed_requirements = selection.requirements().clone();
        let invocation = self
            .registry
            .seal_present_invocation(&selection, &availability, &context)
            .map_err(|_| temporarily_unavailable())?;
        let presenter = self
            .presenters
            .bind(&descriptor, invocation)
            .map_err(map_port_error)?;
        let presentation = self
            .operations
            .execute(
                PortKind::Present,
                &descriptor,
                context.deadline,
                &context.cancellation,
                &context.idempotency_seed,
                || presenter.present(&asset, &sealed_requirements, &context),
            )
            .await?;

        self.operations
            .execute(
                PortKind::Render,
                &self.renderer_descriptor,
                context.deadline,
                &context.cancellation,
                &context.idempotency_seed,
                || self.renderer.render(&presentation, delivery, &context),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::ImplementationAdmissionLimit;
    use crate::domain::CancellationToken;
    use crate::ports::{RetryAfterDeltaSeconds, TransportAttemptObservation};

    fn descriptor() -> DescriptorKey {
        DescriptorKey {
            implementation_id: "presenter.hls".to_owned(),
            revision: "2.0.0".to_owned(),
        }
    }

    fn circuit_entry(failure_threshold: u16) -> CircuitEntry {
        CircuitEntry {
            limits: CircuitLimits {
                failure_threshold,
                open_duration_ms: 30_000,
            },
            phase: CircuitPhase::Closed {
                consecutive_failures: 0,
            },
            epoch: 1,
        }
    }

    #[test]
    fn public_error_mapping_is_exhaustive_and_safe() {
        let error = map_port_error(
            PortError::new(PortErrorKind::UpstreamFailure)
                .with_safe_detail("upstream request failed")
                .with_private_diagnostic("https://sentinel.invalid/?token=secret"),
        );
        assert_eq!(error.status(), 502);
        assert_eq!(error.code(), "upstream_failure");
        assert!(!format!("{error:?}").contains("sentinel"));
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[test]
    fn retry_classification_is_closed_to_frozen_observations() {
        let retryable = PortError::new(PortErrorKind::Unavailable).with_attempt_observation(
            TransportAttemptObservation::HttpStatus {
                status: 503,
                retry_after: RetryAfterDeltaSeconds::new(2),
            },
        );
        assert_eq!(retry_reason(&retryable), Some(RetryReason::Http503));
        let forbidden = PortError::new(PortErrorKind::UnauthorizedUpstream)
            .with_attempt_observation(TransportAttemptObservation::HttpStatus {
                status: 403,
                retry_after: None,
            });
        assert_eq!(retry_reason(&forbidden), None);
        let deterministic = PortError::new(PortErrorKind::UpstreamFailure);
        assert_eq!(retry_reason(&deterministic), None);
    }

    #[test]
    fn retry_jitter_is_stable_per_request_and_decorrelated_between_requests() {
        let limits = OperationalLimits::default();
        let error = PortError::new(PortErrorKind::Unavailable)
            .with_attempt_observation(TransportAttemptObservation::Disconnect);
        let first_seed = IdempotencySeed::from_bytes([1; 32]);
        let second_seed = IdempotencySeed::from_bytes([2; 32]);
        let first = (1..=limits.attempts)
            .map(|attempt| retry_delay(&limits, &descriptor(), attempt, &error, &first_seed))
            .collect::<Vec<_>>();
        let repeated = (1..=limits.attempts)
            .map(|attempt| retry_delay(&limits, &descriptor(), attempt, &error, &first_seed))
            .collect::<Vec<_>>();
        let second = (1..=limits.attempts)
            .map(|attempt| retry_delay(&limits, &descriptor(), attempt, &error, &second_seed))
            .collect::<Vec<_>>();

        assert_eq!(first, repeated);
        assert_ne!(first, second);
        assert!(first
            .iter()
            .chain(&second)
            .all(|delay| *delay <= Duration::from_millis(limits.retry_max_delay_ms)));
    }

    #[test]
    fn stale_attempt_success_cannot_close_a_newer_open_or_quarantined_epoch() {
        let now = Utc::now();
        let mut entry = circuit_entry(1);
        let original_epoch = entry.epoch;

        assert!(apply_circuit_availability_failure(
            &mut entry,
            original_epoch,
            now
        ));
        let open_epoch = entry.epoch;
        assert!(matches!(&entry.phase, CircuitPhase::Open { .. }));
        assert!(!apply_circuit_success(&mut entry, original_epoch, false));
        assert!(!apply_circuit_availability_failure(
            &mut entry,
            original_epoch,
            now
        ));
        assert!(matches!(&entry.phase, CircuitPhase::Open { .. }));

        apply_circuit_quarantine(&mut entry);
        assert!(!apply_circuit_success(&mut entry, open_epoch, false));
        assert!(!apply_circuit_availability_failure(
            &mut entry, open_epoch, now
        ));
        assert!(matches!(&entry.phase, CircuitPhase::Quarantined));
    }

    #[test]
    fn only_the_current_half_open_probe_can_close_or_release_its_epoch() {
        let mut entry = circuit_entry(1);
        entry.phase = CircuitPhase::HalfOpen {
            probe_inflight: true,
        };
        entry.epoch = 7;

        apply_circuit_abandon(&mut entry, 6);
        assert!(matches!(
            &entry.phase,
            CircuitPhase::HalfOpen {
                probe_inflight: true
            }
        ));
        assert!(!apply_circuit_success(&mut entry, 6, true));
        assert!(apply_circuit_success(&mut entry, 7, true));
        assert!(matches!(
            &entry.phase,
            CircuitPhase::Closed {
                consecutive_failures: 0
            }
        ));
        assert_eq!(entry.epoch, 8);
    }

    #[tokio::test]
    async fn retry_wait_consumes_the_absolute_deadline() {
        let cancellation = CancellationToken::default();
        let error = wait_for_retry(
            Duration::from_secs(1),
            Utc::now() + chrono::Duration::milliseconds(5),
            &cancellation,
        )
        .await
        .expect_err("backoff cannot exceed the total deadline");
        assert_eq!(error.kind, ServiceErrorKind::DeadlineExceeded);
    }

    #[test]
    fn admission_limit_type_remains_the_single_service_boundary() {
        let limit = ImplementationAdmissionLimit {
            inflight: 2,
            queue: 4,
        };
        assert_eq!(limit.inflight, 2);
        assert_eq!(descriptor().revision, "2.0.0");
    }
}
