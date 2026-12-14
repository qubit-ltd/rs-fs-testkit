// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Deterministic fixture-only gates at the adapter/SDK boundary.

use std::sync::Arc;
use std::task::Context;
use std::task::Poll;

use object_store::Attribute;
use object_store::Attributes;
use qubit_atomic::Atomic;

use crate::TestStage;
use crate::test_control::internal::ControlState;

static NEXT_CREATE_ID: Atomic<u64> = Atomic::<u64>::const_new(0);

mod internal;

#[cfg(test)]
mod atomic_overflow_probe {
    use super::Atomic;

    #[test]
    fn test_create_identity_increment_rejects_overflow_without_mutation() {
        let counter = Atomic::<u64>::new(u64::MAX);
        assert_eq!(counter.seq_cst().try_fetch_inc(), Err(u64::MAX));
        assert_eq!(counter.load_seq_cst(), u64::MAX);
    }
}

/// Shared explicit test control; the default allows every stage immediately.
///
/// No timers, runtime tasks, or implicit retries are involved. A controlled
/// adapter must not be shared with unrelated operations while a gate is armed.
///
/// # Examples
///
/// ```
/// use qubit_fs_s3_contract::TestControl;
///
/// let control = TestControl::default();
/// assert_eq!(control.put_calls(), 0);
/// ```
#[derive(Clone, Default)]
pub struct TestControl(
    /// Shared gate and observation state used by all control handles.
    Arc<ControlState>,
);

impl TestControl {
    /// Returns bytes acknowledged by the provider since the current gate was
    /// armed.
    ///
    /// # Returns
    ///
    /// The number of bytes acknowledged since the most recent call to `arm`.
    #[must_use]
    pub fn accepted_bytes(&self) -> u64 {
        self.0.accepted.load_seq_cst() as u64
    }

    /// Returns the number of actual SDK PUT dispatches by this adapter.
    ///
    /// # Returns
    ///
    /// The number of PUT futures dispatched by the adapter.
    #[must_use]
    pub fn put_calls(&self) -> usize {
        self.0.puts.load_seq_cst()
    }

    /// Returns the number of abort futures polled at least once.
    ///
    /// # Returns
    ///
    /// The number of abort futures polled by the adapter.
    #[must_use]
    pub fn abort_calls(&self) -> usize {
        self.0.aborts.load_seq_cst()
    }

    /// Returns exact SDK keys confirmed by successful adapter PUT responses.
    #[must_use]
    pub fn created_keys(&self) -> Vec<String> {
        self.0
            .create_ledger
            .lock()
            .expect("create ledger")
            .created_keys
            .iter()
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Takes the exact keys whose create requests were confirmed.
    pub fn take_created_keys(&self) -> Vec<String> {
        std::mem::take(&mut self.0.create_ledger.lock().expect("create ledger").created_keys)
            .into_keys()
            .collect()
    }

    /// Atomically snapshots confirmed and unresolved create requests for
    /// teardown.
    ///
    /// # Returns
    ///
    /// Confirmed keys followed by keys whose create outcomes remain unresolved.
    #[doc(hidden)]
    pub fn take_create_snapshot(&self) -> (Vec<(String, String)>, Vec<(u64, String, String)>) {
        let mut ledger = self.0.create_ledger.lock().expect("create ledger");
        let created = std::mem::take(&mut ledger.created_keys).into_iter().collect();
        let pending = ledger
            .pending_creates
            .iter()
            .map(|(request_id, (key, marker))| (*request_id, key.clone(), marker.clone()))
            .collect();
        (created, pending)
    }

    /// Returns keys for create requests whose outcome did not establish
    /// ownership.
    ///
    /// Every actual create has its own request identity. Confirming or
    /// rejecting one request updates only that identity, even when several
    /// requests target the same key. Canceled requests remain pending because
    /// cancellation does not establish whether the store accepted the PUT.
    pub fn pending_create_keys(&self) -> Vec<String> {
        self.0
            .create_ledger
            .lock()
            .expect("create ledger")
            .pending_creates
            .values()
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Acknowledges arrival at the armed stage without advancing the operation.
    ///
    /// # Parameters
    ///
    /// * `cx` — task context used to register the observer's waker while the
    ///   armed stage has not been reached.
    ///
    /// # Returns
    ///
    /// `Poll::Ready(())` when the stage has been reached; otherwise,
    /// `Poll::Pending` after registering the observer's waker.
    pub fn poll_reached(&self, cx: &mut Context<'_>) -> Poll<()> {
        let mut gate = self.0.gate.lock().expect("test gate lock");
        if gate.reached {
            Poll::Ready(())
        } else {
            gate.observer = Some(cx.waker().clone());
            Poll::Pending
        }
    }

    /// Arms one stage before starting the operation; release an old gate first.
    ///
    /// # Parameters
    ///
    /// * `stage` — operation boundary at which the adapter should pause.
    pub fn arm(&self, stage: TestStage) {
        let mut gate = self.0.gate.lock().expect("test gate lock");
        assert!(gate.stage.is_none(), "release the previous test gate before rearming");
        self.0.accepted.store_seq_cst(0);
        gate.stage = Some(stage);
        gate.reached = false;
    }

    /// Releases a pending operation and removes the armed stage.
    pub fn release(&self) {
        let waker = {
            let mut gate = self.0.gate.lock().expect("test gate lock");
            gate.stage = None;
            gate.operation.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Makes the next polled abort fail once, retaining its session.
    pub fn fail_next_abort(&self) {
        self.0.fail_abort.store_seq_cst(true);
    }

    /// Records accepted bytes independently of facade counters.
    ///
    /// # Parameters
    ///
    /// - `count`: Number of bytes accepted by the adapter.
    pub(crate) fn record_write(&self, count: usize) {
        self.0.accepted.seq_cst().fetch_add(count);
    }

    /// Parks at the selected boundary, acknowledging arrival exactly once.
    ///
    /// # Parameters
    ///
    /// - `stage`: Lifecycle boundary controlled by this gate.
    /// - `cx`: Task context used to register operation and observer wakers.
    ///
    /// # Returns
    ///
    /// `Pending` while the selected stage remains armed; otherwise `Ready(())`.
    pub(crate) fn poll_gate(&self, stage: TestStage, cx: &mut Context<'_>) -> Poll<()> {
        let observer = {
            let mut gate = self.0.gate.lock().expect("test gate lock");
            if gate.stage != Some(stage) {
                return Poll::Ready(());
            }
            gate.reached = true;
            gate.operation = Some(cx.waker().clone());
            gate.observer.take()
        };
        if let Some(observer) = observer {
            observer.wake();
        }
        Poll::Pending
    }

    /// Waits only for an explicit release by the test or probe.
    ///
    /// # Parameters
    ///
    /// - `stage`: Lifecycle boundary to wait at until released.
    pub(crate) async fn wait(&self, stage: TestStage) {
        std::future::poll_fn(|cx| self.poll_gate(stage, cx)).await;
    }

    /// Records dispatch immediately before the SDK PUT future is first polled.
    pub(crate) fn record_put(&self) {
        self.0.puts.seq_cst().fetch_inc();
    }

    /// Starts one independently tracked create request.
    ///
    /// # Parameters
    ///
    /// - `key`: Exact object key sent by the create request.
    ///
    /// # Returns
    ///
    /// The identity required by [`Self::record_created`] or
    /// [`Self::reject_create`] to settle this request. Leave canceled requests
    /// pending for teardown to report.
    pub fn begin_create(&self, key: String) -> u64 {
        let request_id = NEXT_CREATE_ID
            .seq_cst()
            .try_fetch_inc()
            .expect("create request identity exhausted");
        self.0
            .create_ledger
            .lock()
            .expect("create ledger")
            .pending_creates
            .insert(request_id, (key, request_id.to_string()));
        request_id
    }

    /// Returns the unique S3 metadata marker associated with one create
    /// attempt.
    ///
    /// # Parameters
    ///
    /// - `request_id`: Identity returned by [`Self::begin_create`].
    pub fn create_marker(&self, request_id: u64) -> String {
        request_id.to_string()
    }

    /// Builds the SDK attributes that bind a created object to its attempt.
    ///
    /// # Parameters
    ///
    /// - `request_id`: Identity returned by [`Self::begin_create`].
    pub fn create_attributes(&self, request_id: u64) -> Attributes {
        [(
            Attribute::Metadata("qubit-fixture-create-id".into()),
            self.create_marker(request_id),
        )]
        .into_iter()
        .collect()
    }

    /// Returns the current attempt marker for new objects and preserves the
    /// existing marker when a fixture updates an object it already owns.
    ///
    /// # Parameters
    ///
    /// - `key`: Exact SDK key being written.
    /// - `request_id`: New create identity, or `None` to preserve existing
    ///   owned-object metadata.
    pub fn attributes_for_write(&self, key: &str, request_id: Option<u64>) -> Attributes {
        let marker = request_id.map_or_else(
            || {
                self.0
                    .create_ledger
                    .lock()
                    .expect("create ledger")
                    .created_keys
                    .get(key)
                    .cloned()
            },
            |request_id| Some(self.create_marker(request_id)),
        );
        marker
            .map(|marker| {
                [(Attribute::Metadata("qubit-fixture-create-id".into()), marker)]
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns the strongest current create evidence for an exact update key.
    ///
    /// # Parameters
    ///
    /// * `key` — exact SDK key being conditionally updated.
    ///
    /// # Returns
    ///
    /// The confirmed marker, if present, and whether an unresolved create
    /// request is recorded for the key. Confirmed ownership takes precedence.
    pub(crate) fn create_provenance_for_update(&self, key: &str) -> (Option<String>, bool) {
        let ledger = self.0.create_ledger.lock().expect("create ledger");
        if let Some(marker) = ledger.created_keys.get(key) {
            return (Some(marker.clone()), false);
        }
        let pending = ledger
            .pending_creates
            .values()
            .any(|(pending_key, _)| pending_key == key);
        (None, pending)
    }

    /// Checks whether an exact key and marker have confirmed or pending
    /// create provenance.
    ///
    /// # Parameters
    ///
    /// * `key` — exact SDK key whose create ownership is being checked.
    /// * `marker` — create marker recorded for that key.
    ///
    /// # Returns
    ///
    /// `true` when the ledger contains a matching confirmed or pending create.
    pub(crate) fn has_create_provenance(&self, key: &str, marker: &str) -> bool {
        let ledger = self.0.create_ledger.lock().expect("create ledger");
        ledger
            .created_keys
            .get(key)
            .is_some_and(|confirmed_marker| confirmed_marker == marker)
            || ledger
                .pending_creates
                .iter()
                .any(|(request_id, (pending_key, pending_marker))| {
                    pending_key == key && pending_marker == marker && request_id.to_string() == marker
                })
    }

    /// Reconciles HEAD-proven ownership without requeueing a confirmed create.
    ///
    /// The request identity, exact key, and marker must all match. The method
    /// consumes either the pending request or a confirmation that raced with
    /// the teardown snapshot while holding one ledger lock.
    ///
    /// # Parameters
    ///
    /// * `request_id` — identity assigned to the create request.
    /// * `key` — exact SDK key associated with that request.
    /// * `marker` — create marker that must match the ledger entry.
    ///
    /// # Returns
    ///
    /// `true` when matching ownership is consumed from the ledger.
    pub fn reconcile_pending_create(&self, request_id: u64, key: &str, marker: &str) -> bool {
        let mut ledger = self.0.create_ledger.lock().expect("create ledger");
        if ledger
            .pending_creates
            .get(&request_id)
            .is_some_and(|(pending_key, pending_marker)| pending_key == key && pending_marker == marker)
        {
            ledger.pending_creates.remove(&request_id);
            return true;
        }
        if ledger
            .created_keys
            .get(key)
            .is_some_and(|confirmed_marker| confirmed_marker == marker)
        {
            ledger.created_keys.remove(key);
            return true;
        }
        false
    }

    /// Moves this confirmed request's exact key into the owned-key ledger.
    ///
    /// # Parameters
    ///
    /// - `request_id`: Identity returned by `begin_create`.
    pub fn record_created(&self, request_id: u64) {
        let mut ledger = self.0.create_ledger.lock().expect("create ledger");
        if let Some((key, marker)) = ledger.pending_creates.remove(&request_id) {
            ledger.created_keys.insert(key, marker);
        }
    }

    /// Removes this request from the pending ledger after it was explicitly
    /// rejected.
    ///
    /// # Parameters
    ///
    /// - `request_id`: Identity returned by `begin_create`.
    pub fn reject_create(&self, request_id: u64) {
        self.0
            .create_ledger
            .lock()
            .expect("create ledger")
            .pending_creates
            .remove(&request_id);
    }

    /// Records one abort attempt and consumes a configured one-shot failure.
    ///
    /// # Returns
    ///
    /// `true` when the configured abort failure was consumed.
    pub(crate) fn begin_abort(&self) -> bool {
        self.0.aborts.seq_cst().fetch_inc();
        self.0.fail_abort.seq_cst().swap(false)
    }
}

#[cfg(test)]
mod tests {
    use super::TestControl;

    #[test]
    fn test_confirmed_create_is_present_in_teardown_snapshot_during_concurrent_settlement() {
        let control = TestControl::default();
        let key = "race/key".to_owned();
        let request_id = control.begin_create(key.clone());
        let ledger_guard = control.0.create_ledger.lock().expect("create ledger");
        let start = std::sync::Arc::new(std::sync::Barrier::new(3));
        let settling_control = control.clone();
        let settling_start = std::sync::Arc::clone(&start);
        let settlement = std::thread::spawn(move || {
            settling_start.wait();
            settling_control.record_created(request_id);
        });
        let snapshot_control = control.clone();
        let snapshot_start = std::sync::Arc::clone(&start);
        let snapshot = std::thread::spawn(move || {
            snapshot_start.wait();
            snapshot_control.take_create_snapshot()
        });

        start.wait();
        drop(ledger_guard);
        let (confirmed, unresolved) = snapshot.join().expect("teardown snapshot thread");
        settlement.join().expect("create settlement thread");

        assert!(
            confirmed.iter().any(|(candidate, _)| candidate == &key)
                ^ unresolved.iter().any(|(_, candidate, _)| candidate == &key),
            "teardown must observe the confirmed key or its unresolved request"
        );
    }

    #[test]
    fn test_reconcile_pending_create_requires_exact_request_key_and_marker() {
        let control = TestControl::default();
        let request_id = control.begin_create("exact/key".into());
        let marker = control.create_marker(request_id);

        assert!(!control.reconcile_pending_create(request_id, "other/key", &marker));
        assert!(!control.reconcile_pending_create(request_id, "exact/key", "other-marker"));
        assert!(control.reconcile_pending_create(request_id, "exact/key", &marker));
        assert!(control.pending_create_keys().is_empty());
        assert!(control.take_created_keys().is_empty());
    }

    #[test]
    fn test_reconcile_consumes_matching_confirmation_after_snapshot() {
        let control = TestControl::default();
        let request_id = control.begin_create("raced/key".into());
        let marker = control.create_marker(request_id);
        let _snapshot = control.take_create_snapshot();
        control.record_created(request_id);

        assert!(control.reconcile_pending_create(request_id, "raced/key", &marker));
        assert!(control.take_created_keys().is_empty());
    }
}
