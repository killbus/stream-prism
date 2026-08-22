use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::admission::AdmissionSnapshot;
use crate::ports::PortKind;

const HISTOGRAM_BUCKETS: [f64; 9] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 1.0, 5.0, f64::INFINITY];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Outcome {
    Success,
    Invalid,
    Unsatisfied,
    Unauthorized,
    Failure,
    Unavailable,
    Deadline,
    ContractViolation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum RetryReason {
    Disconnect,
    Http429,
    Http502,
    Http503,
    Http504,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MetricScope {
    Global,
    Implementation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum CircuitMetricState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Default)]
struct MetricsInner {
    requests: BTreeMap<RequestLabels, u64>,
    durations: BTreeMap<RequestLabels, Histogram>,
    retries: BTreeMap<RetryLabels, u64>,
    overloads: BTreeMap<OverloadLabels, u64>,
    contract_violations: BTreeMap<PortImplementationLabels, u64>,
    inflight: BTreeMap<ScopeLabels, i64>,
    queue_depth: BTreeMap<String, i64>,
    circuit: BTreeMap<(String, CircuitMetricState), i64>,
    quarantined: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct RequestLabels {
    port: PortKind,
    implementation: String,
    outcome: Outcome,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct RetryLabels {
    port: PortKind,
    implementation: String,
    reason: RetryReason,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct OverloadLabels {
    scope: MetricScope,
    implementation: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct PortImplementationLabels {
    port: PortKind,
    implementation: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct ScopeLabels {
    scope: MetricScope,
    implementation: String,
}

#[derive(Clone, Debug)]
struct Histogram {
    sum: f64,
    count: u64,
    buckets: [u64; HISTOGRAM_BUCKETS.len()],
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            sum: 0.0,
            count: 0,
            buckets: [0; HISTOGRAM_BUCKETS.len()],
        }
    }
}

impl Histogram {
    fn observe(&mut self, value: f64) {
        self.sum += value;
        self.count = self.count.saturating_add(1);
        for (index, upper) in HISTOGRAM_BUCKETS.iter().enumerate() {
            if value <= *upper {
                self.buckets[index] = self.buckets[index].saturating_add(1);
            }
        }
    }
}

/// In-process bounded-cardinality metrics. Callers can only supply a trusted
/// registry implementation ID plus closed enums; URL/request/header/body data
/// has no parameter through which it can become a label.
#[derive(Default)]
pub struct Telemetry {
    inner: Mutex<MetricsInner>,
}

impl Telemetry {
    pub fn record_request(
        &self,
        port: PortKind,
        implementation: &str,
        outcome: Outcome,
        elapsed: Duration,
    ) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        let labels = RequestLabels {
            port,
            implementation,
            outcome,
        };
        let mut inner = self.lock();
        *inner.requests.entry(labels.clone()).or_default() += 1;
        inner
            .durations
            .entry(labels)
            .or_default()
            .observe(elapsed.as_secs_f64());
    }

    pub fn record_retry(&self, port: PortKind, implementation: &str, reason: RetryReason) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        let mut inner = self.lock();
        *inner
            .retries
            .entry(RetryLabels {
                port,
                implementation,
                reason,
            })
            .or_default() += 1;
    }

    pub fn record_overload(&self, scope: MetricScope, implementation: &str) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        let mut inner = self.lock();
        *inner
            .overloads
            .entry(OverloadLabels {
                scope,
                implementation,
            })
            .or_default() += 1;
    }

    pub fn record_contract_violation(&self, port: PortKind, implementation: &str) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        let mut inner = self.lock();
        *inner
            .contract_violations
            .entry(PortImplementationLabels {
                port,
                implementation,
            })
            .or_default() += 1;
    }

    pub fn set_admission(&self, snapshot: &AdmissionSnapshot) {
        let mut inner = self.lock();
        inner.inflight.insert(
            ScopeLabels {
                scope: MetricScope::Global,
                implementation: "none".to_owned(),
            },
            snapshot.global_inflight as i64,
        );
        for (implementation, state) in &snapshot.implementations {
            let Some(implementation) = trusted_implementation(implementation) else {
                continue;
            };
            inner.inflight.insert(
                ScopeLabels {
                    scope: MetricScope::Implementation,
                    implementation: implementation.clone(),
                },
                state.inflight as i64,
            );
            inner
                .queue_depth
                .insert(implementation, state.queued as i64);
        }
    }

    pub fn set_circuit(&self, implementation: &str, current: CircuitMetricState) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        let mut inner = self.lock();
        for state in [
            CircuitMetricState::Closed,
            CircuitMetricState::Open,
            CircuitMetricState::HalfOpen,
        ] {
            inner
                .circuit
                .insert((implementation.clone(), state), i64::from(state == current));
        }
    }

    pub fn set_quarantined(&self, implementation: &str, quarantined: bool) {
        let Some(implementation) = trusted_implementation(implementation) else {
            return;
        };
        self.lock()
            .quarantined
            .insert(implementation, i64::from(quarantined));
    }

    pub fn scrape(&self) -> String {
        let inner = self.lock();
        let mut output = String::new();
        output.push_str("# TYPE stream_prism_requests_total counter\n");
        for (labels, value) in &inner.requests {
            line3(
                &mut output,
                "stream_prism_requests_total",
                ("port", port(labels.port)),
                ("implementation", &labels.implementation),
                ("outcome", outcome(labels.outcome)),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_request_duration_seconds histogram\n");
        for (labels, histogram) in &inner.durations {
            for (index, upper) in HISTOGRAM_BUCKETS.iter().enumerate() {
                let upper = if upper.is_infinite() {
                    "+Inf".to_owned()
                } else {
                    upper.to_string()
                };
                let _ = writeln!(
                    output,
                    "stream_prism_request_duration_seconds_bucket{{port=\"{}\",implementation=\"{}\",outcome=\"{}\",le=\"{}\"}} {}",
                    port(labels.port), labels.implementation, outcome(labels.outcome), upper, histogram.buckets[index]
                );
            }
            let _ = writeln!(output, "stream_prism_request_duration_seconds_sum{{port=\"{}\",implementation=\"{}\",outcome=\"{}\"}} {}", port(labels.port), labels.implementation, outcome(labels.outcome), histogram.sum);
            let _ = writeln!(output, "stream_prism_request_duration_seconds_count{{port=\"{}\",implementation=\"{}\",outcome=\"{}\"}} {}", port(labels.port), labels.implementation, outcome(labels.outcome), histogram.count);
        }
        output.push_str("# TYPE stream_prism_retries_total counter\n");
        for (labels, value) in &inner.retries {
            line3(
                &mut output,
                "stream_prism_retries_total",
                ("port", port(labels.port)),
                ("implementation", &labels.implementation),
                ("reason", retry_reason(labels.reason)),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_overload_total counter\n");
        for (labels, value) in &inner.overloads {
            line2(
                &mut output,
                "stream_prism_overload_total",
                ("scope", scope(labels.scope)),
                ("implementation", &labels.implementation),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_contract_violations_total counter\n");
        for (labels, value) in &inner.contract_violations {
            line2(
                &mut output,
                "stream_prism_contract_violations_total",
                ("port", port(labels.port)),
                ("implementation", &labels.implementation),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_inflight gauge\n");
        for (labels, value) in &inner.inflight {
            line2(
                &mut output,
                "stream_prism_inflight",
                ("scope", scope(labels.scope)),
                ("implementation", &labels.implementation),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_queue_depth gauge\n");
        for (implementation, value) in &inner.queue_depth {
            line1(
                &mut output,
                "stream_prism_queue_depth",
                ("implementation", implementation),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_circuit_state gauge\n");
        for ((implementation, state), value) in &inner.circuit {
            line2(
                &mut output,
                "stream_prism_circuit_state",
                ("implementation", implementation),
                ("state", circuit(*state)),
                *value,
            );
        }
        output.push_str("# TYPE stream_prism_quarantined gauge\n");
        for (implementation, value) in &inner.quarantined {
            line1(
                &mut output,
                "stream_prism_quarantined",
                ("implementation", implementation),
                *value,
            );
        }
        output
    }

    fn lock(&self) -> MutexGuard<'_, MetricsInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn trace_attempt(
    port_kind: PortKind,
    implementation: &str,
    attempt: u8,
    result_outcome: Outcome,
    elapsed: Duration,
) {
    let Some(implementation) = trusted_implementation(implementation) else {
        return;
    };
    tracing::event!(
        tracing::Level::INFO,
        port = port(port_kind),
        implementation = implementation.as_str(),
        attempt = attempt,
        outcome = outcome(result_outcome),
        duration_ms = elapsed.as_millis() as u64,
        "pipeline attempt"
    );
}

fn trusted_implementation(value: &str) -> Option<String> {
    crate::domain::validate_trusted_identifier(value)
        .ok()
        .map(|()| value.to_owned())
}

fn port(value: PortKind) -> &'static str {
    match value {
        PortKind::Resolve => "resolve",
        PortKind::Present => "present",
        PortKind::Render => "render",
    }
}

fn outcome(value: Outcome) -> &'static str {
    match value {
        Outcome::Success => "success",
        Outcome::Invalid => "invalid",
        Outcome::Unsatisfied => "unsatisfied",
        Outcome::Unauthorized => "unauthorized",
        Outcome::Failure => "failure",
        Outcome::Unavailable => "unavailable",
        Outcome::Deadline => "deadline",
        Outcome::ContractViolation => "contract_violation",
    }
}

fn retry_reason(value: RetryReason) -> &'static str {
    match value {
        RetryReason::Disconnect => "disconnect",
        RetryReason::Http429 => "http_429",
        RetryReason::Http502 => "http_502",
        RetryReason::Http503 => "http_503",
        RetryReason::Http504 => "http_504",
    }
}

fn scope(value: MetricScope) -> &'static str {
    match value {
        MetricScope::Global => "global",
        MetricScope::Implementation => "implementation",
    }
}

fn circuit(value: CircuitMetricState) -> &'static str {
    match value {
        CircuitMetricState::Closed => "closed",
        CircuitMetricState::Open => "open",
        CircuitMetricState::HalfOpen => "half_open",
    }
}

fn line1(output: &mut String, name: &str, a: (&str, &str), value: impl std::fmt::Display) {
    let _ = writeln!(output, "{name}{{{}=\"{}\"}} {value}", a.0, a.1);
}

fn line2(
    output: &mut String,
    name: &str,
    a: (&str, &str),
    b: (&str, &str),
    value: impl std::fmt::Display,
) {
    let _ = writeln!(
        output,
        "{name}{{{}=\"{}\",{}=\"{}\"}} {value}",
        a.0, a.1, b.0, b.1
    );
}

fn line3(
    output: &mut String,
    name: &str,
    a: (&str, &str),
    b: (&str, &str),
    c: (&str, &str),
    value: impl std::fmt::Display,
) {
    let _ = writeln!(
        output,
        "{name}{{{}=\"{}\",{}=\"{}\",{}=\"{}\"}} {value}",
        a.0, a.1, b.0, b.1, c.0, c.1
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrape_has_all_nine_series_and_no_untrusted_sentinel() {
        let telemetry = Telemetry::default();
        telemetry.record_request(
            PortKind::Present,
            "presenter.hls",
            Outcome::Success,
            Duration::from_millis(20),
        );
        telemetry.record_retry(PortKind::Present, "presenter.hls", RetryReason::Http503);
        telemetry.record_overload(MetricScope::Implementation, "presenter.hls");
        telemetry.record_contract_violation(PortKind::Present, "presenter.hls");
        telemetry.set_admission(&AdmissionSnapshot {
            global_inflight: 0,
            implementations: BTreeMap::from([(
                "presenter.hls".to_owned(),
                crate::admission::ImplementationAdmissionSnapshot {
                    inflight: 0,
                    queued: 0,
                },
            )]),
        });
        telemetry.set_circuit("presenter.hls", CircuitMetricState::HalfOpen);
        telemetry.set_quarantined("presenter.hls", true);
        telemetry.record_request(
            PortKind::Present,
            "https://sentinel.invalid/?secret=x",
            Outcome::Failure,
            Duration::ZERO,
        );
        let scrape = telemetry.scrape();
        for name in [
            "stream_prism_requests_total",
            "stream_prism_request_duration_seconds",
            "stream_prism_retries_total",
            "stream_prism_overload_total",
            "stream_prism_contract_violations_total",
            "stream_prism_inflight",
            "stream_prism_queue_depth",
            "stream_prism_circuit_state",
            "stream_prism_quarantined",
        ] {
            assert!(scrape.contains(name), "missing {name}");
        }
        assert!(scrape.contains("state=\"half_open\"} 1"));
        assert!(!scrape.contains("sentinel"));
        assert!(!scrape.contains("secret"));
    }
}
