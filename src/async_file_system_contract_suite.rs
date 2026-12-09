// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Stateful runtime-neutral asynchronous filesystem provider contract suite.

pub(crate) use qubit_fs::error::FsErrorKind;
pub(crate) use qubit_fs::error::FsOperation;
pub(crate) use qubit_fs::metadata::FileSystemCapability;
pub(crate) use qubit_fs::path::Path;
pub(crate) use qubit_fs::write::WriteDisposition;
pub(crate) use qubit_io::AsyncOutput;

use crate::AsyncFileSystemFixture;
use crate::ContractReport;
use crate::FileSystemContract;
use crate::contract_context::ContractContext;
use crate::internal::catch_unwind_future;
// Implements property snapshots and bounded limit checks.
mod properties;
// Implements reader contracts.
mod read;
// Implements independently prepared random-access reader contracts.
mod random_access;
// Implements writer and publication contracts.
mod write;
// Implements independently prepared bounded write evidence.
mod write_limit;
// Implements explicit conditional creation evidence.
mod write_if_absent;
// Implements explicit version-conditional replacement evidence.
mod write_if_match;
// Implements strong write guarantee evidence.
mod write_guarantee;
// Implements independent append evidence.
mod append;
// Implements independently seeded creation conflicts.
mod create_conflict;
// Implements independently prepared replacement and truncation.
mod replace;
// Implements independently prepared explicit abort.
mod abort;
// Implements owning write operation lifecycle checks.
mod owning_write;
// Implements stage-acknowledged write cancellation checks.
mod write_cancellation;
// Implements independently prepared metadata checks.
mod stat;
// Implements independently observed directory creation.
mod create_directory;
// Implements independent representation checks.
mod representations;
// Implements independent deletion checks.
mod delete;
// Implements independently prepared recursive deletion.
mod delete_tree;
// Implements independent rename requirements.
mod rename;
// Implements independent hierarchy and object listing.
mod list;
// Implements independent configured-namespace completeness checks.
mod namespace;
// Implements copy and cancellation contracts.
mod basic_copy;
mod copy;
mod copy_cancellation;
// Checks conflict policies and verifies source and target contents.
mod copy_conflict;
mod native_copy;
// Implements independently observed server-side copy requirements.
mod server_side_copy;
// Implements independently observed strong file-copy guarantees.
mod strong_file_copy;
// Implements independently observed strong tree-copy guarantees.
mod strong_tree_copy;
// Implements temporary resource contracts.
mod temp;
// Implements temporary directory lifecycle checks.
mod temp_directory_check;
// Implements temporary-file lifecycle and publication contracts.
mod temp_file_check;
// Implements fixture adaptation and suite lifecycle support.
mod support;

/// Runs asynchronous provider contracts against one isolated fixture.
///
/// # Type Parameters
///
/// * `'a` - Lifetime of the borrowed provider fixture.
///
/// # Examples
///
/// ```
/// # mod support { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/rustdoc_support.rs")); }
/// # use support::fs_rustdoc_support::poll_support;
/// # use support::RustdocAsyncFixture;
/// use qubit_fs_testkit::{AsyncFileSystemContractSuite, FileSystemContract};
///
/// let fixture = RustdocAsyncFixture::new();
/// let mut suite = AsyncFileSystemContractSuite::new(&fixture);
/// poll_support::ready(async {
///     suite.run_contract(FileSystemContract::Properties).await;
/// });
/// assert!(!suite.run().was_interrupted());
/// ```
#[must_use = "the suite must run at least one contract assertion"]
pub struct AsyncFileSystemContractSuite<'a> {
    /// Provider-owned fixture supplying the facade and observation hooks.
    fixture: &'a dyn AsyncFileSystemFixture,
    /// Property snapshot and cleanup state for the current suite run.
    context: ContractContext,
    /// Whether teardown has completed for the current suite run.
    teardown_completed: bool,
}

impl<'a> AsyncFileSystemContractSuite<'a> {
    /// Creates a stateful asynchronous suite borrowing one isolated fixture.
    ///
    /// # Parameters
    ///
    /// * `fixture` - Isolated provider fixture exercised by the suite.
    ///
    /// # Returns
    ///
    /// A suite with a fresh context and captured property snapshot.
    #[inline]
    pub fn new(fixture: &'a dyn AsyncFileSystemFixture) -> Self {
        Self {
            fixture,
            context: ContractContext::new(fixture.file_system().properties()),
            teardown_completed: false,
        }
    }

    /// Returns the report currently accumulated by this suite.
    ///
    /// # Returns
    ///
    /// The checks recorded so far, including checks that are pending or failed.
    #[inline]
    pub fn report(&self) -> &ContractReport {
        self.context.report()
    }

    /// Returns retained evidence, including registered interruption evidence.
    ///
    /// After an outer execution future is dropped, inspect
    /// `run().cleanup().failures()` for evidence actually registered by the
    /// suite. Copy and write cancellation checks can retain a
    /// `ContractWriterFailure<AsyncCopyOperation>` or
    /// `ContractWriterFailure<AsyncWriteAllOperation>`; inspect the owning
    /// operation and take its recovery writer when one is available. If the
    /// suite's guarded abort is interrupted, its source can retain a
    /// `ContractWriterFailure<AsyncFileWriter>` for retry. Taking recovery
    /// transfers writer ownership to the caller. If the caller drops its own
    /// `abort_async` future, it must keep and recover or clean up that writer
    /// according to the backend contract; this suite cannot reacquire it or
    /// register evidence for that caller-owned abort. The fixture owner is
    /// responsible for cleanup of resources the report does not retain.
    /// `finish` retries only suite-recorded cleanup and fixture teardown.
    /// Neither recovery nor successful cleanup clears the interruption or
    /// satisfies the failed check.
    ///
    /// # Returns
    ///
    /// Evidence currently retained by the suite. An interrupted run remains
    /// interrupted after cleanup succeeds, and its requirements remain
    /// unsatisfied.
    #[inline]
    pub const fn run(&self) -> &crate::ContractRun {
        &self.context.run
    }

    /// Executes all phases once and retains evidence across cancellation.
    ///
    /// Dropping this future stops suite polling and preserves the cleanup
    /// ledger; an already-issued provider or remote request may continue
    /// independently. Call `finish` under a separate cleanup budget to
    /// retry teardown. A retry can complete cleanup but does not erase the
    /// original interruption or make the run successful. Keep the fixture
    /// owner alive until cleanup is confirmed.
    /// A run requested after cleanup has started returns a lifecycle failure;
    /// create a fresh fixture and suite for another run.
    ///
    /// # Returns
    ///
    /// The evidence accumulated so far, including any interrupted execution.
    pub async fn run_all(&mut self) -> &crate::ContractRun {
        self.run_selected(&FileSystemContract::ALL, None).await
    }

    /// Executes one phase once and retains its result in the borrowing suite.
    ///
    /// Returns a lifecycle failure without running checks if cleanup has
    /// already started. Use a fresh fixture and suite for another run.
    ///
    /// # Parameters
    ///
    /// * `contract` - Contract phase to execute.
    ///
    /// # Returns
    ///
    /// Evidence accumulated for the selected phase, including interruption.
    pub async fn run_contract(&mut self, contract: FileSystemContract) -> &crate::ContractRun {
        self.run_selected(&[contract], None).await
    }

    /// Executes one selected check in a fresh session and retains its cleanup
    /// result.
    ///
    /// Returns a lifecycle failure without running checks if cleanup has
    /// already started. Use a fresh fixture and suite for another run.
    ///
    /// # Parameters
    ///
    /// * `id` - Identity of the check to execute.
    ///
    /// # Returns
    ///
    /// Evidence accumulated for the selected check, including interruption.
    pub async fn run_check(&mut self, id: crate::ContractCheckId) -> &crate::ContractRun {
        self.run_selected(&[id.contract()], Some(id)).await
    }

    /// Runs the selected contract phases once and records cleanup evidence.
    ///
    /// A focused check is registered before provider I/O begins so interrupted
    /// execution remains distinguishable from an omitted check.
    /// `contracts` defines the phase loop; when `selected` is present, that
    /// identity determines the single focused check dispatched in each selected
    /// contract phase.
    ///
    /// # Parameters
    ///
    /// - `contracts`: Contract phases to execute in order.
    /// - `selected`: Optional check to run in its owning contract phase.
    ///
    /// # Returns
    ///
    /// The run report after execution and fixture cleanup complete.
    async fn run_selected(
        &mut self,
        contracts: &[FileSystemContract],
        selected: Option<crate::ContractCheckId>,
    ) -> &crate::ContractRun {
        if self.context.run.started {
            self.context.run.failures.push(crate::ContractFailure::message_only(
                "session already started; create a fresh fixture for another run",
            ));
            return &self.context.run;
        }
        if self.context.run.cleanup.attempts > 0 {
            self.context.run.failures.push(crate::ContractFailure::message_only(
                "session cleanup already started; create a fresh fixture for another run",
            ));
            return &self.context.run;
        }
        self.context.run.started = true;
        if let Some(id) = selected {
            let spec = crate::internal::check_catalog::specification(id);
            self.context.run.report.register(id, spec.capability);
            self.context.begin_check(id);
        } else {
            for contract in contracts {
                self.context.prepare_phase(*contract, true);
            }
        }
        for contract in contracts {
            let result = catch_unwind_future(async {
                match selected {
                    Some(id) => self.dispatch_check(id).await,
                    None => self.dispatch_contract(*contract).await,
                }
            })
            .await;
            match result {
                Ok(Ok(())) => {}
                Ok(Err(failure)) => {
                    self.context.fail(failure);
                    break;
                }
                Err(payload) => {
                    let mut failure = crate::ContractFailure::panicked("contract execution panicked", payload);
                    if let Some(id) = selected.or(self.context.active_check()) {
                        failure = failure.at(id);
                    }
                    self.context.fail(failure);
                    break;
                }
            }
        }
        self.context.begin("cleanup");
        if let Err(payload) = catch_unwind_future(self.finish()).await {
            self.context
                .run
                .failures
                .push(crate::ContractFailure::panicked("cleanup failed", payload));
        }
        self.context.run.completed = true;
        &self.context.run
    }

    /// Resolves the selected check without running sibling checks.
    ///
    /// The identity's contract determines the owning check driver. A driver
    /// failure is returned with the check identity attached when applicable.
    ///
    /// # Parameters
    ///
    /// - `id`: Check identity whose owning driver should execute.
    ///
    /// # Errors
    ///
    /// Returns the failure produced by the selected check driver.
    async fn dispatch_check(&mut self, id: crate::ContractCheckId) -> Result<(), crate::ContractFailure> {
        match id.contract() {
            FileSystemContract::Copy => self.check_copy_item(id).await,
            FileSystemContract::TempResources => self.check_temp_item(id).await,
            FileSystemContract::List => self.check_list_item(id).await,
            FileSystemContract::Rename => self.check_rename_item(id).await,
            FileSystemContract::Delete => self.check_delete_item(id).await,
            FileSystemContract::Representations => self.check_representation_item(id).await,
            FileSystemContract::CreateDirectory => self.check_create_directory_item(id).await,
            FileSystemContract::Properties => self.check_properties_item(id).await,
            FileSystemContract::Stat => self.check_stat_item(id).await,
            FileSystemContract::Read => self.check_read_item(id).await,
            FileSystemContract::Write => self.check_write_item(id).await,
            FileSystemContract::ErrorContext => self.check_error_context().await,
        }
    }

    /// Dispatches one complete contract phase to its asynchronous checks.
    ///
    /// A check failure stops the phase and is returned with its diagnostic
    /// context for the suite to record.
    ///
    /// # Parameters
    ///
    /// - `contract`: Contract phase whose checks should run.
    ///
    /// # Errors
    ///
    /// Returns the first check failure produced by the selected phase.
    async fn dispatch_contract(&mut self, contract: FileSystemContract) -> Result<(), crate::ContractFailure> {
        match contract {
            FileSystemContract::Properties => self.check_properties().await?,
            FileSystemContract::Stat => self.check_stat().await?,
            FileSystemContract::Read => self.check_read().await?,
            FileSystemContract::Write => {
                self.check_write().await?;
            }
            FileSystemContract::List => self.check_list().await?,
            FileSystemContract::CreateDirectory => self.check_create_directory().await?,
            FileSystemContract::Representations => self.check_representations().await?,
            FileSystemContract::Delete => {
                self.check_delete().await?;
                self.check_delete_tree().await?;
            }
            FileSystemContract::Copy => {
                self.check_copy().await?;
            }
            FileSystemContract::Rename => {
                self.check_rename().await?;
            }
            FileSystemContract::TempResources => self.check_temp_resources().await?,
            FileSystemContract::ErrorContext => self.check_error_context().await?,
        }
        Ok(())
    }
}
