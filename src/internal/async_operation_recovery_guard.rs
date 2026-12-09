// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Retains an asynchronous execution operation when its suite future is
//! dropped.

use crate::ContractCheckId;
use crate::ContractFailure;
use crate::ContractWriterFailure;
use crate::internal::probe_disarm_guard::ProbeDisarmGuard;

/// Owns an operation until normal recovery or transfers it before probe disarm.
///
/// # Type Parameters
///
/// - `O`: Sendable provider operation retained while its execution is pending.
pub(crate) struct AsyncOperationRecoveryGuard<'a, O: Send + 'static> {
    /// Operation retaining any provider recovery responsibility.
    operation: Option<O>,
    /// Probe guard that releases the provider gate after operation transfer.
    probe: Option<ProbeDisarmGuard<'a>>,
    /// Check identity attached to retained evidence.
    id: ContractCheckId,
    /// Whether the operation still owns a recovery responsibility.
    has_recovery: fn(&O) -> bool,
    /// Diagnostic recorded when execution is interrupted.
    interruption: &'static str,
}

impl<'a, O: Send + 'static> AsyncOperationRecoveryGuard<'a, O> {
    /// Couples an admitted operation to its still-armed probe.
    ///
    /// # Parameters
    ///
    /// - `operation`: Provider operation whose recovery responsibility must be
    ///   retained.
    /// - `probe`: Armed probe gate released after the operation is transferred.
    /// - `id`: Contract check associated with an interruption diagnostic.
    /// - `has_recovery`: Predicate reporting whether the operation still needs
    ///   recovery.
    /// - `interruption`: Static diagnostic recorded if execution is dropped
    ///   mid-flight.
    pub(crate) fn new(
        operation: O,
        probe: ProbeDisarmGuard<'a>,
        id: ContractCheckId,
        has_recovery: fn(&O) -> bool,
        interruption: &'static str,
    ) -> Self {
        Self {
            operation: Some(operation),
            probe: Some(probe),
            id,
            has_recovery,
            interruption,
        }
    }

    /// Borrows the operation while its execution future is being polled.
    ///
    /// # Panics
    ///
    /// Panics if the operation has already been transferred from this guard.
    pub(crate) fn operation_mut(&mut self) -> &mut O {
        self.operation
            .as_mut()
            .expect("operation recovery guard owns its operation")
    }

    /// Transfers the operation before releasing the probe gate.
    ///
    /// # Panics
    ///
    /// Panics if the operation or probe has already been transferred.
    pub(crate) fn finish(mut self) -> (O, bool) {
        let operation = self
            .operation
            .take()
            .expect("operation recovery guard transfers its operation once");
        let disarmed = self
            .probe
            .as_mut()
            .expect("operation recovery guard owns its probe")
            .disarm();
        drop(self.probe.take());
        (operation, disarmed)
    }
}

impl<O: Send + 'static> Drop for AsyncOperationRecoveryGuard<'_, O> {
    /// Stores recovery responsibility synchronously, then disarms the probe.
    fn drop(&mut self) {
        if self.operation.as_ref().is_some_and(self.has_recovery) {
            let operation = self
                .operation
                .take()
                .expect("operation recovery guard retains its operation");
            let failure = ContractFailure::with_owned_source(
                self.interruption,
                ContractWriterFailure::new(ContractFailure::message_only(self.interruption).at(self.id), operation),
            )
            .at(self.id);
            self.probe
                .as_mut()
                .expect("operation recovery guard owns its probe")
                .record_failure(failure);
        }
        self.operation.take();
        drop(self.probe.take());
    }
}
