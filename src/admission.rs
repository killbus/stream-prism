use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use tokio::sync::Notify;

use crate::domain::CancellationToken;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImplementationAdmissionLimit {
    pub inflight: usize,
    pub queue: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdmissionConfigError {
    InvalidGlobalLimit,
    InvalidImplementationLimit(String),
    DuplicateImplementation(String),
}

impl fmt::Display for AdmissionConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGlobalLimit => f.write_str("global inflight limit is invalid"),
            Self::InvalidImplementationLimit(id) => {
                write!(f, "admission limits are invalid for implementation {id}")
            }
            Self::DuplicateImplementation(id) => {
                write!(f, "admission limits are duplicated for implementation {id}")
            }
        }
    }
}

impl std::error::Error for AdmissionConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverloadScope {
    Global,
    Implementation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    UnknownImplementation,
    Overloaded(OverloadScope),
    Cancelled,
    DeadlineExceeded,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmissionSnapshot {
    pub global_inflight: usize,
    pub implementations: BTreeMap<String, ImplementationAdmissionSnapshot>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImplementationAdmissionSnapshot {
    pub inflight: usize,
    pub queued: usize,
}

#[derive(Debug)]
struct ImplementationState {
    limit: ImplementationAdmissionLimit,
    logical_operations: usize,
    inflight: usize,
    queue: VecDeque<Arc<Ticket>>,
}

#[derive(Debug)]
struct CoordinatorState {
    global_inflight: usize,
    next_ticket: u64,
    implementations: BTreeMap<String, ImplementationState>,
}

#[derive(Debug)]
struct Ticket {
    id: u64,
    notify: Notify,
}

/// One lock owns both global and per-implementation counters. This is the
/// atomicity boundary: a waiter holds a queue ticket, never either execution
/// permit, until both counters can be incremented in the same critical section.
#[derive(Debug)]
pub struct AdmissionCoordinator {
    global_limit: usize,
    state: Mutex<CoordinatorState>,
}

impl AdmissionCoordinator {
    pub fn new(
        global_limit: usize,
        limits: impl IntoIterator<Item = (String, ImplementationAdmissionLimit)>,
    ) -> Result<Arc<Self>, AdmissionConfigError> {
        if !(1..=4096).contains(&global_limit) {
            return Err(AdmissionConfigError::InvalidGlobalLimit);
        }
        let mut implementations = BTreeMap::new();
        for (implementation, limit) in limits {
            if implementation.is_empty()
                || implementation.len() > 128
                || !(1..=1024).contains(&limit.inflight)
                || limit.inflight > global_limit
                || limit.queue > 4096
            {
                return Err(AdmissionConfigError::InvalidImplementationLimit(
                    implementation,
                ));
            }
            if implementations
                .insert(
                    implementation.clone(),
                    ImplementationState {
                        limit,
                        logical_operations: 0,
                        inflight: 0,
                        queue: VecDeque::new(),
                    },
                )
                .is_some()
            {
                return Err(AdmissionConfigError::DuplicateImplementation(
                    implementation,
                ));
            }
        }
        Ok(Arc::new(Self {
            global_limit,
            state: Mutex::new(CoordinatorState {
                global_inflight: 0,
                next_ticket: 1,
                implementations,
            }),
        }))
    }

    /// Reserves one bounded logical-operation slot for the complete lifetime
    /// of an implementation call, including retry backoff. Execution permits
    /// remain shorter lived and are reacquired for each individual attempt.
    pub fn enter_operation(
        self: &Arc<Self>,
        implementation: &str,
    ) -> Result<LogicalOperationPermit, AdmissionError> {
        let mut state = self.lock_state();
        let implementation_state = state
            .implementations
            .get_mut(implementation)
            .ok_or(AdmissionError::UnknownImplementation)?;
        let capacity = implementation_state
            .limit
            .inflight
            .saturating_add(implementation_state.limit.queue);
        if implementation_state.logical_operations >= capacity {
            return Err(AdmissionError::Overloaded(OverloadScope::Implementation));
        }
        implementation_state.logical_operations += 1;
        Ok(LogicalOperationPermit::new(
            self.clone(),
            implementation.to_owned(),
        ))
    }

    pub async fn acquire(
        self: &Arc<Self>,
        implementation: &str,
        deadline: DateTime<Utc>,
        cancellation: &CancellationToken,
    ) -> Result<AdmissionPermit, AdmissionError> {
        if cancellation.is_cancelled() {
            return Err(AdmissionError::Cancelled);
        }
        if deadline <= Utc::now() {
            return Err(AdmissionError::DeadlineExceeded);
        }

        let ticket = {
            let mut state = self.lock_state();
            let can_run_globally = state.global_inflight < self.global_limit;
            let can_run_implementation = state
                .implementations
                .get(implementation)
                .ok_or(AdmissionError::UnknownImplementation)?;
            if can_run_implementation.queue.is_empty()
                && can_run_globally
                && can_run_implementation.inflight < can_run_implementation.limit.inflight
            {
                state
                    .implementations
                    .get_mut(implementation)
                    .ok_or(AdmissionError::UnknownImplementation)?
                    .inflight += 1;
                state.global_inflight += 1;
                return Ok(AdmissionPermit::new(
                    self.clone(),
                    implementation.to_owned(),
                ));
            }
            if can_run_implementation.queue.len() >= can_run_implementation.limit.queue {
                let scope = if !can_run_globally {
                    OverloadScope::Global
                } else {
                    OverloadScope::Implementation
                };
                return Err(AdmissionError::Overloaded(scope));
            }
            let ticket = Arc::new(Ticket {
                id: state.next_ticket,
                notify: Notify::new(),
            });
            state.next_ticket = state.next_ticket.wrapping_add(1).max(1);
            state
                .implementations
                .get_mut(implementation)
                .ok_or(AdmissionError::UnknownImplementation)?
                .queue
                .push_back(ticket.clone());
            ticket
        };
        let mut queued = QueuedTicket {
            coordinator: self.clone(),
            implementation: implementation.to_owned(),
            ticket_id: ticket.id,
            armed: true,
        };

        loop {
            // A wake-up and cancellation/deadline can become ready together.
            // Recheck the terminal conditions before attempting admission so a
            // notification cannot admit an already-abandoned ticket.
            if cancellation.is_cancelled() {
                return Err(AdmissionError::Cancelled);
            }
            if deadline <= Utc::now() {
                return Err(AdmissionError::DeadlineExceeded);
            }
            if let Some(permit) = self.try_acquire_ticket(implementation, ticket.id)? {
                queued.armed = false;
                return Ok(permit);
            }
            let remaining = (deadline - Utc::now())
                .to_std()
                .map_err(|_| AdmissionError::DeadlineExceeded)?;
            tokio::select! {
                _ = ticket.notify.notified() => {}
                _ = cancellation.cancelled() => return Err(AdmissionError::Cancelled),
                _ = tokio::time::sleep(remaining) => return Err(AdmissionError::DeadlineExceeded),
            }
        }
    }

    pub fn snapshot(&self) -> AdmissionSnapshot {
        let state = self.lock_state();
        AdmissionSnapshot {
            global_inflight: state.global_inflight,
            implementations: state
                .implementations
                .iter()
                .map(|(id, implementation)| {
                    (
                        id.clone(),
                        ImplementationAdmissionSnapshot {
                            inflight: implementation.inflight,
                            queued: implementation.queue.len(),
                        },
                    )
                })
                .collect(),
        }
    }

    fn try_acquire_ticket(
        self: &Arc<Self>,
        implementation: &str,
        ticket_id: u64,
    ) -> Result<Option<AdmissionPermit>, AdmissionError> {
        let mut state = self.lock_state();
        let can_run_globally = state.global_inflight < self.global_limit;
        let implementation_state = state
            .implementations
            .get_mut(implementation)
            .ok_or(AdmissionError::UnknownImplementation)?;
        let is_head = implementation_state
            .queue
            .front()
            .is_some_and(|ticket| ticket.id == ticket_id);
        if is_head
            && can_run_globally
            && implementation_state.inflight < implementation_state.limit.inflight
        {
            implementation_state.queue.pop_front();
            implementation_state.inflight += 1;
            state.global_inflight += 1;
            return Ok(Some(AdmissionPermit::new(
                self.clone(),
                implementation.to_owned(),
            )));
        }
        Ok(None)
    }

    fn remove_ticket(&self, implementation: &str, ticket_id: u64) {
        let mut state = self.lock_state();
        let mut should_wake = false;
        if let Some(implementation_state) = state.implementations.get_mut(implementation) {
            let was_head = implementation_state
                .queue
                .front()
                .is_some_and(|ticket| ticket.id == ticket_id);
            implementation_state
                .queue
                .retain(|ticket| ticket.id != ticket_id);
            should_wake = was_head;
        }
        if should_wake {
            Self::wake_eligible(&state, self.global_limit);
        }
    }

    fn release(&self, implementation: &str) {
        let mut state = self.lock_state();
        if let Some(implementation_state) = state.implementations.get_mut(implementation) {
            implementation_state.inflight = implementation_state.inflight.saturating_sub(1);
            state.global_inflight = state.global_inflight.saturating_sub(1);
        }
        Self::wake_eligible(&state, self.global_limit);
    }

    fn leave_operation(&self, implementation: &str) {
        let mut state = self.lock_state();
        if let Some(implementation_state) = state.implementations.get_mut(implementation) {
            implementation_state.logical_operations =
                implementation_state.logical_operations.saturating_sub(1);
        }
    }

    fn wake_eligible(state: &CoordinatorState, global_limit: usize) {
        if state.global_inflight >= global_limit {
            return;
        }
        // Waking one head per implementation creates no worker tasks and lets
        // each contender atomically recheck both counters under the same lock.
        for implementation in state.implementations.values() {
            if implementation.inflight < implementation.limit.inflight {
                if let Some(ticket) = implementation.queue.front() {
                    ticket.notify.notify_one();
                }
            }
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, CoordinatorState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Debug)]
#[must_use = "dropping the permit releases the logical-operation slot"]
pub struct LogicalOperationPermit {
    coordinator: Arc<AdmissionCoordinator>,
    implementation: String,
    released: bool,
}

impl LogicalOperationPermit {
    fn new(coordinator: Arc<AdmissionCoordinator>, implementation: String) -> Self {
        Self {
            coordinator,
            implementation,
            released: false,
        }
    }
}

impl Drop for LogicalOperationPermit {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            self.coordinator.leave_operation(&self.implementation);
        }
    }
}

struct QueuedTicket {
    coordinator: Arc<AdmissionCoordinator>,
    implementation: String,
    ticket_id: u64,
    armed: bool,
}

impl Drop for QueuedTicket {
    fn drop(&mut self) {
        if self.armed {
            self.coordinator
                .remove_ticket(&self.implementation, self.ticket_id);
        }
    }
}

#[derive(Debug)]
#[must_use = "dropping the permit releases both admission slots"]
pub struct AdmissionPermit {
    coordinator: Arc<AdmissionCoordinator>,
    implementation: String,
    released: bool,
}

impl AdmissionPermit {
    fn new(coordinator: Arc<AdmissionCoordinator>, implementation: String) -> Self {
        Self {
            coordinator,
            implementation,
            released: false,
        }
    }
}

impl Drop for AdmissionPermit {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            self.coordinator.release(&self.implementation);
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use chrono::Duration;
    use std::future::Future;
    use std::time::Duration as StdDuration;
    use tokio::sync::{mpsc, oneshot};

    use super::*;

    const TEST_TIMEOUT: StdDuration = StdDuration::from_secs(2);

    fn coordinator() -> Arc<AdmissionCoordinator> {
        AdmissionCoordinator::new(
            2,
            [
                (
                    "slow".to_owned(),
                    ImplementationAdmissionLimit {
                        inflight: 1,
                        queue: 1,
                    },
                ),
                (
                    "free".to_owned(),
                    ImplementationAdmissionLimit {
                        inflight: 1,
                        queue: 1,
                    },
                ),
            ],
        )
        .expect("valid admission limits")
    }

    async fn wait_until(mut condition: impl FnMut() -> bool) {
        tokio::time::timeout(TEST_TIMEOUT, async {
            while !condition() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("condition becomes true before timeout");
    }

    async fn finishes<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(TEST_TIMEOUT, future)
            .await
            .expect("future completes before timeout")
    }

    #[tokio::test]
    async fn queued_ticket_holds_no_global_permit_and_other_implementation_runs() {
        let coordinator = coordinator();
        let cancellation = CancellationToken::default();
        let deadline = Utc::now() + Duration::seconds(2);
        let slow = coordinator
            .acquire("slow", deadline, &cancellation)
            .await
            .expect("first slow request is admitted");
        let waiting = {
            let coordinator = coordinator.clone();
            let cancellation = cancellation.clone();
            tokio::spawn(async move { coordinator.acquire("slow", deadline, &cancellation).await })
        };
        wait_until(|| coordinator.snapshot().implementations["slow"].queued == 1).await;
        assert_eq!(coordinator.snapshot().global_inflight, 1);
        let free = coordinator
            .acquire("free", deadline, &cancellation)
            .await
            .expect("independent implementation is admitted");
        assert_eq!(coordinator.snapshot().global_inflight, 2);
        drop(free);
        drop(slow);
        let queued_permit = finishes(waiting)
            .await
            .expect("waiter task joins")
            .expect("queued request is admitted");
        drop(queued_permit);
        assert_eq!(coordinator.snapshot().global_inflight, 0);
    }

    #[tokio::test]
    async fn retry_backoff_residency_is_bounded_without_holding_execution_permits() {
        let coordinator = coordinator();
        let first = coordinator
            .enter_operation("slow")
            .expect("first logical operation enters");
        let execution = coordinator
            .acquire(
                "slow",
                Utc::now() + Duration::seconds(2),
                &CancellationToken::default(),
            )
            .await
            .expect("first attempt executes");
        drop(execution);

        // Simulate the first operation's retry backoff: its logical slot stays
        // resident while its execution permit has already been released.
        assert_eq!(coordinator.snapshot().global_inflight, 0);
        let second = coordinator
            .enter_operation("slow")
            .expect("queue capacity admits a second logical operation");
        assert!(matches!(
            coordinator.enter_operation("slow"),
            Err(AdmissionError::Overloaded(OverloadScope::Implementation))
        ));

        let independent = coordinator
            .enter_operation("free")
            .expect("another implementation remains isolated");
        drop(independent);
        drop(first);
        let replacement = coordinator
            .enter_operation("slow")
            .expect("dropping residency releases logical capacity");
        drop(replacement);
        drop(second);
    }

    #[tokio::test]
    async fn queue_bound_and_cancellation_cleanup_are_exact() {
        let coordinator = coordinator();
        let deadline = Utc::now() + Duration::seconds(2);
        let holder = coordinator
            .acquire("slow", deadline, &CancellationToken::default())
            .await
            .expect("holder admitted");
        let cancellation = CancellationToken::default();
        let waiter = {
            let coordinator = coordinator.clone();
            let cancellation = cancellation.clone();
            tokio::spawn(async move { coordinator.acquire("slow", deadline, &cancellation).await })
        };
        wait_until(|| coordinator.snapshot().implementations["slow"].queued == 1).await;
        assert!(matches!(
            coordinator
                .acquire("slow", deadline, &CancellationToken::default())
                .await,
            Err(AdmissionError::Overloaded(OverloadScope::Implementation))
        ));
        cancellation.cancel();
        assert!(matches!(
            finishes(waiter).await.expect("waiter task joins"),
            Err(AdmissionError::Cancelled)
        ));
        assert_eq!(coordinator.snapshot().implementations["slow"].queued, 0);
        drop(holder);
    }

    #[tokio::test]
    async fn tickets_are_admitted_in_fifo_order_within_an_implementation() {
        let coordinator = AdmissionCoordinator::new(
            1,
            [(
                "ordered".to_owned(),
                ImplementationAdmissionLimit {
                    inflight: 1,
                    queue: 2,
                },
            )],
        )
        .expect("valid admission limits");
        let deadline = Utc::now() + Duration::seconds(10);
        let holder = coordinator
            .acquire("ordered", deadline, &CancellationToken::default())
            .await
            .expect("holder admitted");
        let (acquired_tx, mut acquired_rx) = mpsc::unbounded_channel();
        let (release_first_tx, release_first_rx) = oneshot::channel();
        let first = {
            let coordinator = coordinator.clone();
            let acquired_tx = acquired_tx.clone();
            tokio::spawn(async move {
                let permit = coordinator
                    .acquire("ordered", deadline, &CancellationToken::default())
                    .await
                    .expect("first waiter admitted");
                acquired_tx.send(1).expect("receiver remains open");
                let _ = release_first_rx.await;
                drop(permit);
            })
        };
        wait_until(|| coordinator.snapshot().implementations["ordered"].queued == 1).await;
        let second = {
            let coordinator = coordinator.clone();
            tokio::spawn(async move {
                let permit = coordinator
                    .acquire("ordered", deadline, &CancellationToken::default())
                    .await
                    .expect("second waiter admitted");
                acquired_tx.send(2).expect("receiver remains open");
                drop(permit);
            })
        };
        wait_until(|| coordinator.snapshot().implementations["ordered"].queued == 2).await;

        drop(holder);
        assert_eq!(finishes(acquired_rx.recv()).await, Some(1));
        let snapshot = coordinator.snapshot();
        assert_eq!(snapshot.global_inflight, 1);
        assert_eq!(snapshot.implementations["ordered"].inflight, 1);
        assert_eq!(snapshot.implementations["ordered"].queued, 1);
        release_first_tx
            .send(())
            .expect("first waiter remains active");
        assert_eq!(finishes(acquired_rx.recv()).await, Some(2));
        finishes(first).await.expect("first waiter task joins");
        finishes(second).await.expect("second waiter task joins");
        assert_eq!(coordinator.snapshot().global_inflight, 0);
    }

    #[tokio::test]
    async fn dropping_a_waiting_future_removes_its_ticket() {
        let coordinator = coordinator();
        let deadline = Utc::now() + Duration::seconds(10);
        let holder = coordinator
            .acquire("slow", deadline, &CancellationToken::default())
            .await
            .expect("holder admitted");
        let waiter = {
            let coordinator = coordinator.clone();
            tokio::spawn(async move {
                coordinator
                    .acquire("slow", deadline, &CancellationToken::default())
                    .await
            })
        };
        wait_until(|| coordinator.snapshot().implementations["slow"].queued == 1).await;

        waiter.abort();
        assert!(finishes(waiter)
            .await
            .expect_err("aborted waiter does not complete")
            .is_cancelled());
        wait_until(|| coordinator.snapshot().implementations["slow"].queued == 0).await;
        assert_eq!(coordinator.snapshot().global_inflight, 1);
        drop(holder);
    }

    #[tokio::test]
    async fn deadline_removes_ticket_without_releasing_the_active_permit() {
        let coordinator = coordinator();
        let holder = coordinator
            .acquire(
                "slow",
                Utc::now() + Duration::seconds(2),
                &CancellationToken::default(),
            )
            .await
            .expect("holder admitted");

        let result = coordinator
            .acquire(
                "slow",
                Utc::now() + Duration::milliseconds(20),
                &CancellationToken::default(),
            )
            .await;

        assert!(matches!(result, Err(AdmissionError::DeadlineExceeded)));
        let snapshot = coordinator.snapshot();
        assert_eq!(snapshot.global_inflight, 1);
        assert_eq!(snapshot.implementations["slow"].inflight, 1);
        assert_eq!(snapshot.implementations["slow"].queued, 0);
        drop(holder);
    }

    #[tokio::test]
    async fn cancelled_head_wakes_the_next_fifo_ticket() {
        let coordinator = AdmissionCoordinator::new(
            1,
            [(
                "ordered".to_owned(),
                ImplementationAdmissionLimit {
                    inflight: 1,
                    queue: 2,
                },
            )],
        )
        .expect("valid admission limits");
        let deadline = Utc::now() + Duration::seconds(10);
        let holder = coordinator
            .acquire("ordered", deadline, &CancellationToken::default())
            .await
            .expect("holder admitted");
        let first_cancellation = CancellationToken::default();
        let first = {
            let coordinator = coordinator.clone();
            let cancellation = first_cancellation.clone();
            tokio::spawn(async move {
                coordinator
                    .acquire("ordered", deadline, &cancellation)
                    .await
            })
        };
        wait_until(|| coordinator.snapshot().implementations["ordered"].queued == 1).await;
        let second = {
            let coordinator = coordinator.clone();
            tokio::spawn(async move {
                coordinator
                    .acquire("ordered", deadline, &CancellationToken::default())
                    .await
            })
        };
        wait_until(|| coordinator.snapshot().implementations["ordered"].queued == 2).await;

        first_cancellation.cancel();
        assert!(matches!(
            finishes(first).await.expect("first waiter task joins"),
            Err(AdmissionError::Cancelled)
        ));
        drop(holder);
        let permit = finishes(second)
            .await
            .expect("second waiter task joins")
            .expect("second waiter is admitted");
        assert_eq!(coordinator.snapshot().implementations["ordered"].queued, 0);
        drop(permit);
    }

    #[test]
    fn rejects_invalid_and_duplicate_limits() {
        assert!(matches!(
            AdmissionCoordinator::new(0, []),
            Err(AdmissionConfigError::InvalidGlobalLimit)
        ));
        assert!(matches!(
            AdmissionCoordinator::new(
                1,
                [("implementation".to_owned(), ImplementationAdmissionLimit { inflight: 2, queue: 0 })]
            ),
            Err(AdmissionConfigError::InvalidImplementationLimit(id)) if id == "implementation"
        ));
        assert!(matches!(
            AdmissionCoordinator::new(
                1,
                [
                    ("duplicate".to_owned(), ImplementationAdmissionLimit { inflight: 1, queue: 0 }),
                    ("duplicate".to_owned(), ImplementationAdmissionLimit { inflight: 1, queue: 0 }),
                ]
            ),
            Err(AdmissionConfigError::DuplicateImplementation(id)) if id == "duplicate"
        ));
    }

    #[tokio::test]
    async fn rejects_unknown_implementation_without_changing_counters() {
        let coordinator = coordinator();
        let result = coordinator
            .acquire(
                "missing",
                Utc::now() + Duration::seconds(2),
                &CancellationToken::default(),
            )
            .await;
        assert!(matches!(result, Err(AdmissionError::UnknownImplementation)));
        assert_eq!(coordinator.snapshot().global_inflight, 0);
    }
}
