// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Cancelling a probe releases its gate only after its execution is dropped.

use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;

use qubit_fs::path::Path;

use crate::ContractFailure;
use crate::FixtureResult;
use crate::contract_context::ContractContext;

/// Releases a fixture gate once and retains errors even during unwinding.
///
/// Declare this guard before the execution future so reverse drop order
/// cancels provider execution first. Disarming never starts filesystem I/O.
pub(crate) struct ProbeDisarmGuard<'a> {
    /// Operation that releases the fixture's probe gate.
    disarm: Box<dyn Fn() -> FixtureResult<()> + Send + Sync + 'a>,
    /// Suite-owned sink that retains disarm failures.
    failures: &'a mut Vec<ContractFailure>,
    /// Optional suite resource ledger borrowed independently of failures.
    resources: Option<(
        &'a mut Vec<crate::internal::tracked_resource::TrackedResource>,
        &'a mut u64,
        &'static str,
    )>,
    /// Whether the release operation still needs to be attempted.
    armed: bool,
}

impl<'a> ProbeDisarmGuard<'a> {
    /// Creates a guard that releases a probe gate and records release failures.
    ///
    /// # Parameters
    ///
    /// - `disarm`: operation that releases the gate without starting filesystem
    ///   I/O.
    /// - `failures`: suite-owned vector that receives any release error or
    ///   panic.
    ///
    /// # Returns
    ///
    /// A guard armed to invoke `disarm` once, either explicitly or during drop.
    pub(crate) fn new(
        disarm: impl Fn() -> FixtureResult<()> + Send + Sync + 'a,
        failures: &'a mut Vec<ContractFailure>,
    ) -> Self {
        Self {
            disarm: Box::new(disarm),
            failures,
            resources: None,
            armed: true,
        }
    }

    /// Creates a probe guard that can record independently verified paths.
    ///
    /// # Parameters
    ///
    /// - `disarm`: Operation that releases the gate without starting I/O.
    /// - `failures`: Run failure list that receives release errors or panics.
    /// - `resources`: Resource ledger that receives independently verified
    ///   paths.
    /// - `resource_index`: Monotonic index assigned to newly recorded
    ///   resources.
    /// - `owner_check`: Check identity responsible for recorded resources.
    ///
    /// # Returns
    ///
    /// A guard that releases the gate and can record verified resource
    /// ownership.
    pub(crate) fn with_resource_ledger(
        disarm: impl Fn() -> FixtureResult<()> + Send + Sync + 'a,
        failures: &'a mut Vec<ContractFailure>,
        resources: &'a mut Vec<crate::internal::tracked_resource::TrackedResource>,
        resource_index: &'a mut u64,
        owner_check: &'static str,
    ) -> Self {
        Self {
            disarm: Box::new(disarm),
            failures,
            resources: Some((resources, resource_index, owner_check)),
            armed: true,
        }
    }

    /// Transfers a confirmed resource path to the suite cleanup ledger.
    ///
    /// # Parameters
    ///
    /// - `path`: Resource path independently confirmed as created.
    pub(crate) fn record_created(&mut self, path: Path) {
        if let Some((resources, resource_index, owner_check)) = &mut self.resources {
            ContractContext::record_resource_parts(resources, resource_index, path, owner_check);
        }
    }

    /// Retains an interruption diagnostic before this guard releases its gate.
    ///
    /// # Parameters
    ///
    /// - `failure`: Failure to retain if dropping the active operation is
    ///   interrupted.
    pub(crate) fn record_failure(&mut self, failure: ContractFailure) {
        self.failures.push(failure);
    }

    /// Disarms once, recording the original error or panic without unwinding.
    ///
    /// # Returns
    ///
    /// `true` if cleanup succeeded or had already been attempted; `false` if
    /// cleanup returned an error or panicked.
    pub(crate) fn disarm(&mut self) -> bool {
        if !self.armed {
            return true;
        }
        self.armed = false;
        match catch_unwind(AssertUnwindSafe(|| (self.disarm)())) {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                self.failures
                    .push(ContractFailure::with_source("probe disarm failed", error));
                false
            }
            Err(payload) => {
                self.failures
                    .push(ContractFailure::panicked("probe disarm panicked", payload));
                false
            }
        }
    }
}

impl Drop for ProbeDisarmGuard<'_> {
    /// Records disarm failures without causing a second unwind.
    fn drop(&mut self) {
        let _ = self.disarm();
    }
}
