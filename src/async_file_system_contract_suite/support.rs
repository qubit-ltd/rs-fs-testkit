// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Implements fixture adaptation and suite lifecycle support.

use std::any::Any;
use std::panic::resume_unwind;

use super::AsyncFileSystemContractSuite;
use super::FileSystemCapability;
use super::Path;
use crate::ContractCheckId;
use crate::ContractCheckOutcome;
use crate::FixtureError;
use crate::FixtureSupport;

impl<'a> AsyncFileSystemContractSuite<'a> {
    /// Cleans resources created by individually executed asynchronous phases.
    ///
    /// The first cleanup attempt closes resource preparation and all run
    /// entry points, even when cleanup fails or this future is cancelled. Call
    /// `finish` again to retry cleanup; create a fresh fixture and suite for
    /// another run. A successful retry updates cleanup state only: it does not
    /// clear an interrupted run or satisfy its requirements. Automatic cleanup
    /// during `run_contract`, `run_check`, or `run_all` retains facade cleanup
    /// and fixture teardown failures in the
    /// returned run's cleanup report. If this future is cancelled, the suite
    /// retains its cleanup ledger and attempt state for a later retry, while
    /// the fixture owner remains responsible for recovery if cleanup cannot
    /// complete. `finish` retries only suite-recorded facade cleanup and
    /// fixture teardown; it does not resume or recover a provider write, copy,
    /// or temporary-resource session. A caller can recover only resources
    /// actually retained in an error source; the fixture owner remains
    /// responsible for cleanup when an interrupted check's local resource is
    /// absent from the report.
    ///
    /// # Panics
    ///
    /// Panics when a recorded resource cannot be inspected or deleted, or
    /// fixture teardown returns an error or panics. Inspect the run's cleanup
    /// report after catching this panic; a later call retries failed cleanup
    /// and teardown. Failures remain in the report after a successful retry.
    pub async fn finish(&mut self) {
        if let Err(payload) = self.finish_capture().await {
            resume_unwind(payload);
        }
    }

    /// Resolves a fixture path or identifies setup failure at the contract
    /// boundary.
    ///
    /// # Parameters
    ///
    /// * `relative` - Resource name relative to the current contract phase.
    ///
    /// # Returns
    ///
    /// The provider path mapped by the fixture.
    ///
    /// # Panics
    ///
    /// Panics when the fixture cannot map the generated relative name.
    #[must_use]
    #[inline]
    pub fn path(&self, relative: &str) -> Path {
        let relative = self.context.relative_name(relative);
        self.fixture
            .path(&relative)
            .expect("async contract: fixture path failed")
    }

    /// Returns whether the cached property snapshot advertises a capability.
    ///
    /// # Parameters
    ///
    /// * `capability` - Capability to query in the captured snapshot.
    ///
    /// # Returns
    ///
    /// `true` when the provider advertises the capability.
    #[must_use]
    #[inline]
    pub fn capable(&self, capability: FileSystemCapability) -> bool {
        self.context.properties().capabilities().supports(capability)
    }

    /// Seeds a resource and makes fixture support mandatory for the contract.
    ///
    /// # Parameters
    ///
    /// * `relative` - Resource name relative to the current contract phase.
    /// * `bytes` - Exact content to publish.
    /// * `contract` - Contract label used in failure diagnostics.
    ///
    /// # Returns
    ///
    /// The provider path of the seeded file.
    ///
    /// # Panics
    ///
    /// Panics when cleanup has started, fixture setup fails, or the required
    /// seed hook is unsupported. A failed or cancelled cleanup attempt does
    /// not reopen resource preparation.
    #[must_use]
    pub async fn required_seed(&mut self, relative: &str, bytes: &[u8], contract: &str) -> Path {
        assert!(
            self.context.run.cleanup.attempts == 0,
            "session cleanup already started; create a fresh fixture for resource preparation"
        );
        let relative = self.context.relative_name(relative);
        match self
            .fixture
            .seed_file(&relative, bytes)
            .await
            .expect("async contract: fixture seed failed")
        {
            FixtureSupport::Supported(path) => {
                self.context.record_created(path.clone());
                path
            }
            FixtureSupport::Unsupported => {
                panic!("{contract} contract: advertised capability requires fixture.seed_file support")
            }
        }
    }

    /// Runs asynchronous cleanup and fixture teardown while preserving
    /// failures.
    ///
    /// # Errors
    ///
    /// Returns the accumulated cleanup and teardown failures.
    pub(super) async fn finish_capture(&mut self) -> Result<(), Box<dyn Any + Send>> {
        self.context.run.cleanup.attempts += 1;
        self.context.run.cleanup.completed = false;
        let failure_start = self.context.run.cleanup.failures.len();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.fixture.file_system())) {
            Ok(file_system) => self.context.cleanup_async(file_system).await,
            Err(payload) => {
                self.context.run.cleanup.failures.push(crate::ContractFailure::panicked(
                    "fixture filesystem accessor panicked during cleanup",
                    payload,
                ));
            }
        }
        let mut teardown_failure = None;
        if !self.teardown_completed {
            let teardown = crate::internal::catch_unwind_future(async { self.fixture.teardown().await }).await;
            match teardown {
                Ok(Ok(())) => {
                    self.teardown_completed = true;
                }
                Ok(Err(error)) => {
                    teardown_failure = Some(format!("[fs-testkit:cleanup/teardown] {error}"));
                    self.context
                        .run
                        .cleanup
                        .failures
                        .push(crate::ContractFailure::with_source("fixture teardown failed", error));
                }
                Err(payload) => {
                    self.context
                        .run
                        .cleanup
                        .failures
                        .push(crate::ContractFailure::panicked("fixture teardown panicked", payload));
                    teardown_failure = Some("[fs-testkit:cleanup/teardown] fixture teardown panicked".to_owned());
                }
            }
        }
        if self.context.run.cleanup.failures.len() == failure_start && teardown_failure.is_none() {
            self.context.run.cleanup.completed = true;
            return Ok(());
        }
        let mut summary = self.context.run.cleanup.failures[failure_start..]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if let Some(failure) = teardown_failure {
            summary.push(failure);
        }
        Err(Box::new(FixtureError::new(summary.join("; "))))
    }

    /// Returns an ordinary structured failure for fixture or contract errors.
    ///
    /// # Errors
    ///
    /// Returns a contract failure when path preparation fails or the
    /// filesystem does not report the generated path as missing.
    pub(super) async fn check_error_context(&mut self) -> Result<(), crate::ContractFailure> {
        let id = ContractCheckId::ErrorContext;
        self.context.begin_check(crate::ContractCheckId::ErrorContext);
        let relative = self.context.relative_name("missing");
        let path = self.fixture.path(&relative).map_err(|error| {
            crate::ContractFailure::with_source("error/context: path preparation failed", error).at(id)
        })?;
        let error = match self.fixture.file_system().stat(&path).await {
            Ok(_) => {
                return Err(
                    crate::ContractFailure::message_only("error/context: missing path unexpectedly exists").at(id),
                );
            }
            Err(error) => error,
        };
        crate::internal::verify_missing_error(error, &path, self.context.properties().info().provider_id(), id)?;
        self.context.record_check(id, None, ContractCheckOutcome::Passed);
        Ok(())
    }
}
