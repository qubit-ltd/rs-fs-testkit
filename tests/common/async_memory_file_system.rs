// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! A deliberately small asynchronous SPI-backed provider used to self-test
//! contract suites.

#![allow(dead_code)]

use std::collections::HashMap;
#[cfg(feature = "async")]
use std::future;
#[cfg(feature = "async")]
use std::future::Future;
use std::io::Result as IoResult;
#[cfg(feature = "async")]
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
#[cfg(feature = "async")]
use std::task::Context;
#[cfg(feature = "async")]
use std::task::Poll;
#[cfg(feature = "async")]
use std::task::Wake;
#[cfg(feature = "async")]
use std::task::Waker;

use qubit_fs as qfs;
#[cfg(feature = "async")]
use qubit_fs::AsyncFileSystem;
use qubit_fs::copy::CopyConflictPolicy;
use qubit_fs::copy::CopyFailureState;
use qubit_fs::copy::CopyMethod;
use qubit_fs::copy::CopyMode;
use qubit_fs::copy::CopyOptions;
use qubit_fs::copy::CopyOutcome;
use qubit_fs::copy::CopyStats;
use qubit_fs::copy::ServerSidePreference;
use qubit_fs::directory::CreateDirectoryOutcome;
use qubit_fs::directory::DeleteOutcome;
use qubit_fs::error::FsError;
use qubit_fs::error::FsErrorKind;
use qubit_fs::error::FsOperation;
use qubit_fs::error::FsResult;
use qubit_fs::metadata::AchievedAtomicity;
use qubit_fs::metadata::AtomicityRequirement;
use qubit_fs::metadata::DirEntry;
use qubit_fs::metadata::DurabilityRequirement;
use qubit_fs::metadata::FileKind;
use qubit_fs::metadata::FileMetadata;
use qubit_fs::metadata::FileSystemCapabilities;
use qubit_fs::metadata::FileSystemCapability;
use qubit_fs::metadata::FileSystemId;
use qubit_fs::metadata::FileSystemInfo;
use qubit_fs::metadata::FileSystemLimits;
use qubit_fs::metadata::FileSystemProperties;
use qubit_fs::metadata::OpenedFileInfo;
use qubit_fs::metadata::PublicationMethod;
use qubit_fs::metadata::ResourceVersion;
use qubit_fs::metadata::SymlinkPolicy;
use qubit_fs::metadata::WriteOutcome;
use qubit_fs::path::Path;
use qubit_fs::path::PathConstraints;
use qubit_fs::path::PathSemantics;
use qubit_fs::read::ChecksumPolicy;
use qubit_fs::rename::RenameFailureState;
use qubit_fs::rename::RenameOutcome;
#[cfg(feature = "async")]
use qubit_fs::spi::AsyncDirectoryStreamSession;
#[cfg(feature = "async")]
use qubit_fs::spi::AsyncFileSystemSpi;
#[cfg(feature = "async")]
use qubit_fs::spi::AsyncFileWriteSession;
#[cfg(feature = "async")]
use qubit_fs::spi::AsyncTempResourceSpi;
use qubit_fs::spi::CopyAttempt;
use qubit_fs::spi::CopyDeclineReason;
use qubit_fs::spi::CopyRequest;
use qubit_fs::spi::CreateDirectoryRequest;
use qubit_fs::spi::CreateTempDirectoryRequest;
use qubit_fs::spi::CreateTempFileRequest;
use qubit_fs::spi::DeleteDirectoryRequest;
use qubit_fs::spi::DeleteFileRequest;
use qubit_fs::spi::ListRequest;
use qubit_fs::spi::OpenReaderRequest;
use qubit_fs::spi::OpenWriterRequest;
#[cfg(feature = "async")]
use qubit_fs::spi::OpenedAsyncDirectoryStream;
#[cfg(feature = "async")]
use qubit_fs::spi::OpenedAsyncReader;
#[cfg(feature = "async")]
use qubit_fs::spi::OpenedAsyncTempDirectory;
#[cfg(feature = "async")]
use qubit_fs::spi::OpenedAsyncTempFile;
#[cfg(feature = "async")]
use qubit_fs::spi::OpenedAsyncWriter;
use qubit_fs::spi::PersistRequest;
use qubit_fs::spi::ProviderProperties;
use qubit_fs::spi::RenameRequest;
use qubit_fs::spi::SpiCopyFailure;
#[cfg(feature = "async")]
use qubit_fs::spi::SpiFuture;
use qubit_fs::spi::SpiPersistFailure;
use qubit_fs::spi::SpiRenameFailure;
use qubit_fs::spi::StatRequest;
use qubit_fs::spi::StatResponse;
use qubit_fs::temp::PersistFailureState;
use qubit_fs::temp::PersistOutcome;
use qubit_fs::write::WriteAbortOutcome;
use qubit_fs::write::WriteDisposition;
#[cfg(feature = "async")]
use qubit_fs::write::WriteFailure;
use qubit_fs::write::WriteFailureState;
use qubit_fs::write::WriteOptions;
use qubit_fs::write::WritePrecondition;
#[cfg(feature = "async")]
use qubit_io::AsyncInput;
#[cfg(feature = "async")]
use qubit_io::AsyncOutput;

use super::MemoryFixture;
use super::UnavailableScenario;
use super::async_memory_write_cancellation_probe::AsyncMemoryWriteCancellationProbe;
use super::memory_file_system::listed_entries;
use super::memory_file_system::provider_properties;
use super::shared_model::Entry;
use super::shared_model::FixtureHook;
use super::shared_model::FixtureHookErrorPlan;
use super::write_gate::WriteGate;
use crate::qubit_fs_testkit as testkit;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::AsyncCopyCancellationStage;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::AsyncCopyFixtureCase;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::AsyncFileSystemFixture;
use crate::qubit_fs_testkit::AsyncWriteCancellationStage;
use crate::qubit_fs_testkit::AsyncWriteFixtureCase;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::CopyCancellationProbe;
use crate::qubit_fs_testkit::CopyFixtureCase;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::FixtureError;
#[cfg(feature = "async")]
use crate::qubit_fs_testkit::FixtureFuture;
use crate::qubit_fs_testkit::FixtureResult;
use crate::qubit_fs_testkit::FixtureSupport;
use crate::qubit_fs_testkit::WriteCancellationProbe;

type RecordedReadRequest = (Option<u64>, Option<u64>);

#[cfg(feature = "async")]
struct WakeFlag(AtomicUsize);

#[cfg(feature = "async")]
impl Wake for WakeFlag {
    fn wake(self: Arc<Self>) {
        self.0.store(1, Ordering::Release);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.store(1, Ordering::Release);
    }
}

/// Drives a runtime-neutral future using its actual wake notifications.
#[cfg(feature = "async")]
pub(crate) fn run_controlled<T>(future: impl Future<Output = T>) -> T {
    let mut future = Box::pin(future);
    let flag = Arc::new(WakeFlag(AtomicUsize::new(1)));
    let waker = Waker::from(Arc::clone(&flag));
    let mut context = Context::from_waker(&waker);
    for _ in 0..1024 {
        flag.0.store(0, Ordering::Release);
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => assert!(
                flag.0.load(Ordering::Acquire) != 0,
                "controlled future returned Pending without scheduling a wake"
            ),
        }
    }
    panic!("controlled future exceeded the poll budget");
}

/// Async fixture whose copy pipeline exposes one real pending point per stage.
#[cfg(feature = "async")]
#[must_use]
pub struct AsyncMemoryFixture {
    file_system: AsyncFileSystem,
    fault: AsyncMemoryFault,
    stage: Arc<Mutex<AsyncCopyCancellationStage>>,
    copy_gate: Arc<Mutex<CopyGate>>,
    write_gate: Arc<Mutex<WriteGate>>,
    writer_abort_release: Arc<AtomicBool>,
    writer_abort_calls: Arc<AtomicUsize>,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    versions: Arc<Mutex<HashMap<String, u64>>>,
    supports_cancellation_cases: bool,
    supports_write_cancellation: bool,
    unavailable_copy_stage: Option<AsyncCopyCancellationStage>,
    unavailable_write_stage: Option<AsyncWriteCancellationStage>,
    path_calls: Arc<AtomicUsize>,
    teardown_calls: AtomicUsize,
    limits: FileSystemLimits,
    unavailable_case: Option<UnavailableScenario>,
    invalid_probe_path: Option<&'static str>,
    path_error_call: Option<usize>,
    seed_file_calls: Arc<AtomicUsize>,
    seed_directory_calls: Arc<AtomicUsize>,
    unavailable_file_seed_call: Option<usize>,
    unavailable_directory_seed_call: Option<usize>,
    file_seed_error_call: Option<usize>,
    directory_seed_error_call: Option<usize>,
    exists_calls: Arc<AtomicUsize>,
    exists_error_call: Option<usize>,
    fixture_hook_errors: Arc<Mutex<FixtureHookErrorPlan>>,
    temp_creation_calls: Arc<AtomicUsize>,
    temp_creation_error_call: Arc<AtomicUsize>,
    temp_cleanup_calls: Arc<AtomicUsize>,
    temp_cleanup_error_call: Arc<AtomicUsize>,
    cleanup_stat_panics: Arc<AtomicBool>,
    read_requests: Arc<Mutex<Vec<RecordedReadRequest>>>,
    reader_calls: Arc<AtomicUsize>,
    read_error_call: Arc<AtomicUsize>,
    rename_calls: Arc<AtomicUsize>,
}

/// Shared stage gate used by the asynchronous cancellation self-test.
#[cfg(feature = "async")]
struct CopyGate {
    stage: AsyncCopyCancellationStage,
    pending_before_reached: u8,
    target_reached: bool,
    armed: bool,
    execution_live: bool,
    ever_reached: bool,
    fail_acknowledgement: bool,
    never_acknowledges: bool,
    delay_next_acknowledgement: bool,
    acknowledgement_polls: usize,
    fail_disarm: bool,
    disarm_calls: usize,
    waker: Option<Waker>,
}

#[cfg(feature = "async")]
impl CopyGate {
    /// Creates a disarmed gate with no retained caller waker.
    #[must_use]
    fn new() -> Self {
        Self {
            stage: AsyncCopyCancellationStage::NativeAttempt,
            pending_before_reached: 0,
            target_reached: false,
            armed: false,
            execution_live: false,
            ever_reached: false,
            fail_acknowledgement: false,
            never_acknowledges: false,
            delay_next_acknowledgement: false,
            acknowledgement_polls: 0,
            fail_disarm: false,
            disarm_calls: 0,
            waker: None,
        }
    }

    /// Arms a stage with two deliberate pre-acknowledgement suspensions.
    fn arm(&mut self, stage: AsyncCopyCancellationStage) {
        self.stage = stage;
        self.pending_before_reached = 2;
        self.target_reached = false;
        self.acknowledgement_polls = 0;
        self.armed = true;
        self.waker = None;
    }

    /// Returns whether this gate currently controls the supplied stage.
    fn controls(&self, stage: AsyncCopyCancellationStage) -> bool {
        self.armed && self.stage == stage
    }

    /// Suspends the provider operation until the target stage is reached.
    fn poll_stage(&mut self, stage: AsyncCopyCancellationStage, context: &Context<'_>) -> Poll<()> {
        if !self.armed || self.stage != stage {
            return Poll::Ready(());
        }
        self.waker = Some(context.waker().clone());
        if self.pending_before_reached != 0 {
            self.pending_before_reached -= 1;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        if !self.target_reached {
            self.target_reached = true;
            self.ever_reached = true;
            context.waker().wake_by_ref();
        }
        Poll::Pending
    }

    /// Polls stage acknowledgement using the caller's real waker.
    fn poll_reached(&mut self, context: &Context<'_>) -> Poll<FixtureResult<()>> {
        self.acknowledgement_polls += 1;
        if self.never_acknowledges {
            self.waker = Some(context.waker().clone());
            return Poll::Pending;
        }
        if self.target_reached {
            if self.delay_next_acknowledgement {
                self.delay_next_acknowledgement = false;
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            if self.fail_acknowledgement {
                return Poll::Ready(Err(FixtureError::new("injected copy acknowledgement failure")));
            }
            return Poll::Ready(Ok(()));
        }
        if !self.armed {
            return Poll::Ready(Err(FixtureError::new(
                "asynchronous copy cancellation gate was disarmed before acknowledgement",
            )));
        }
        self.waker = Some(context.waker().clone());
        Poll::Pending
    }

    /// Releases the gate and wakes the operation owner, without doing I/O.
    fn disarm(&mut self) -> FixtureResult<()> {
        if self.execution_live {
            return Err(FixtureError::new("probe was disarmed before dropping execute future"));
        }
        self.armed = false;
        self.target_reached = false;
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
        if self.fail_disarm {
            return Err(FixtureError::new("injected copy probe disarm failure"));
        }
        Ok(())
    }
}

/// Provider-owned cancellation probe backed by the memory fixture gate.
#[cfg(feature = "async")]
struct AsyncMemoryCopyCancellationProbe {
    case: AsyncCopyFixtureCase,
    gate: Arc<Mutex<CopyGate>>,
    case_panics: bool,
}

#[cfg(feature = "async")]
impl CopyCancellationProbe for AsyncMemoryCopyCancellationProbe {
    /// Returns the isolated request controlled by this probe.
    fn case(&self) -> &AsyncCopyFixtureCase {
        if self.case_panics {
            panic!("injected copy cancellation case panic");
        }
        &self.case
    }

    /// Reports only the provider-observed target stage.
    fn poll_reached(&self, context: &mut Context<'_>) -> Poll<FixtureResult<()>> {
        self.gate
            .lock()
            .expect("async copy gate lock must succeed")
            .poll_reached(context)
    }

    /// Releases the gate without starting an asynchronous operation.
    fn disarm(&self) -> FixtureResult<()> {
        let mut gate = self.gate.lock().expect("async copy gate lock must succeed");
        gate.disarm_calls += 1;
        gate.disarm()
    }
}

#[cfg(feature = "async")]
impl Drop for AsyncMemoryCopyCancellationProbe {
    /// Ensures a dropped probe cannot leave a provider gate armed.
    fn drop(&mut self) {
        let _ = self.gate.lock().expect("async copy gate lock must succeed").disarm();
    }
}

/// Future that drives one provider stage gate with caller wake notifications.
#[cfg(feature = "async")]
struct CopyGateFuture {
    gate: Arc<Mutex<CopyGate>>,
    stage: AsyncCopyCancellationStage,
}

#[cfg(feature = "async")]
impl Future for CopyGateFuture {
    type Output = ();

    /// Polls the gate and never completes while cancellation owns it.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut gate = self.gate.lock().expect("async copy gate lock must succeed");
        gate.execution_live = true;
        gate.poll_stage(self.stage, context)
    }
}

#[cfg(feature = "async")]
impl Drop for CopyGateFuture {
    fn drop(&mut self) {
        self.gate
            .lock()
            .expect("async copy gate lock must succeed")
            .execution_live = false;
    }
}

/// Waits at a provider stage and remains pending after explicit disarm.
#[cfg(feature = "async")]
async fn wait_copy_gate(gate: Arc<Mutex<CopyGate>>, stage: AsyncCopyCancellationStage) -> ! {
    CopyGateFuture { gate, stage }.await;
    future::pending().await
}

/// A single injected asynchronous provider defect used by the self-test matrix.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg(feature = "async")]
pub enum AsyncMemoryFault {
    /// Publishes a copy destination while falsely reporting an unpublished
    /// abort.
    CopyAbortPublishes,
    /// Publishes staged bytes while falsely reporting an unpublished abort.
    WriteAbortPublishes,
    /// Publishes a non-empty write prefix before a confirmed gate suspension.
    WriteAbortPublishesPartial,
    /// Panics while retrieving either cancellation probe case.
    CancellationCasePanics,
    /// Panics while retrieving a cancellation case and fails gate disarm.
    CancellationCasePanicsAndDisarmFails,
    /// Behaves conformingly.
    None,
    /// Reports a missing path as an existing file.
    MissingPathExists,
    /// Returns directory metadata for an existing file.
    WrongStatMetadata,
    /// Returns file metadata without a known length.
    StatUnknownLength,
    /// Returns a known file length that differs from the seeded content.
    StatWrongLength,
    /// Fails metadata observations for existing entries.
    StatFails,
    /// Fails one indexed metadata observation for an existing entry.
    StatFailsOnCall(usize),
    /// Claims recursive creation while omitting ancestors.
    RecursiveCreateLeavesParentsMissing,
    /// Fails directory creation before publishing any path.
    CreateDirectoryFails,
    /// Fails a repeated directory create request that permits existing paths.
    CreateDirectoryFailsOnExistsOk,
    /// Ignores `exists_ok = false` for an already existing directory.
    IgnoreDirectoryExistsOk,
    /// Rejects an existing directory with the wrong error kind.
    DirectoryRejectPermissionDenied,
    /// Rejects an existing directory with an incorrect provider identity.
    DirectoryRejectWrongProvider,
    /// Returns `AlreadyExists` after removing the existing directory.
    DirectoryRejectRemovesTarget,
    /// Ignores an explicitly stale deletion condition.
    IgnoreDeleteIfMatch,
    /// Returns bytes different from the provider's seeded content.
    ReadWrongBytes,
    /// Fails when opening a provider-owned reader.
    ReadFails,
    /// Panics when opening a provider-owned reader.
    ReadPanics,
    /// Accepts writes but does not publish their bytes.
    WriteDropsBytes,
    /// Fails when opening a provider-owned writer.
    WriteFails,
    /// Produces a listing entry outside the requested namespace.
    ListEscapesNamespace,
    /// Returns no entries for a non-empty requested directory.
    EmptyList,
    /// Reports an independently seeded file as a directory in list results.
    ListFileAsDirectory,
    /// Reports an independently seeded directory as a file in list results.
    ListDirectoryAsFile,
    /// Reports an independently seeded file using the flat-object list kind.
    ListFileAsObject,
    /// Ignores non-recursive depth limits while preserving path filters.
    ListAlwaysRecursive,
    /// Returns direct children only, even for recursive filtered requests.
    ListAlwaysDirectChildren,
    /// Omits metadata explicitly requested by the caller.
    ListDropsMetadata,
    /// Reports deletion success without removing the resource.
    DeleteNoOp,
    /// Reports copy success without publishing the target bytes.
    CopyDropsTarget,
    /// Reports rename success without moving the resource.
    RenameNoOp,
    /// Reports a rename outcome with identities different from the request.
    RenameWrongOutcome,
    /// Copies a directory root without its descendants.
    DirectoryCopyDropsChildren,
    /// Reports successful overwrite while retaining the old destination bytes.
    CopyOverwriteKeepsTarget,
    /// Publishes the fallback copy during recovery abort while claiming it
    /// remained unpublished.
    CopyConflictAbortPublishesAsUnchanged,
    /// Publishes through a native method despite requiring server-side copy.
    ServerSideCopyFallsBack,
    /// Fails stage acknowledgement in the copy cancellation probe.
    CopyCancelAcknowledgeFails,
    /// Keeps provider-stage acknowledgement pending after the stage is reached.
    CopyCancelNeverAcknowledges,
    /// Fails probe disarm after releasing the copy gate.
    CopyCancelDisarmFails,
    /// Fails copy execution before the selected cancellation stage is reached.
    CopyCancelFailsBeforeStage,
    /// Fails a server-side-required copy before publishing a target.
    ServerSideCopyFails,
    /// Reports temporary cleanup success without removing the resource.
    TempCleanupNoOp,
    /// Fails temporary file and directory creation requests.
    TempCreationFails,
    /// Fails temporary resource keep before publishing it.
    TempKeepFails,
    /// Fails temporary persist before publishing it.
    TempPersistFails,
    /// Drops file bytes while publishing a temporary file but keeps the path.
    TempKeepDropsFileContents,
    /// Drops temporary-file bytes during persist while keeping the target path.
    TempPersistDropsFileContents,
    /// Reports the independent temporary-content read hook as unsupported.
    TempReadHookUnsupported,
    /// Reports the independent temporary-content write hook as unsupported.
    TempWriteHookUnsupported,
    /// Drops temporary-directory descendants during keep while keeping the
    /// root.
    TempKeepDropsDirectoryChildren,
    /// Drops temporary-directory descendants during persist while keeping the
    /// root.
    TempPersistDropsDirectoryChildren,
    /// Drops descendants only when replacing a temporary-directory target.
    TempOverwriteDropsDirectoryChildren,
    /// Fails one temporary cleanup attempt.
    TempCleanupFailsOnce,
    /// Fails independent observation in the owning-write cancellation probe.
    WriteCancelObserveFails,
    /// Fails stage acknowledgement in the owning-write cancellation probe.
    WriteCancelAcknowledgeFails,
    /// Keeps owning-write stage acknowledgement pending after the stage is
    /// reached.
    WriteCancelNeverAcknowledges,
    /// Fails accepted-byte observation in the owning-write cancellation probe.
    WriteCancelAcceptedBytesFails,
    /// Fails probe disarm after releasing the provider gate.
    WriteCancelDisarmFails,
    /// Appends by replacing existing bytes.
    AppendOverwrites,
    /// Ignores CreateNew and replaces an existing destination.
    CreateNewOverwrites,
    /// Replaces only a prefix and leaves the old file suffix intact.
    ReplaceKeepsSuffix,
    /// Fails the first explicit abort while retaining a recoverable writer.
    AbortFailsOnce,
    /// Fails recovery abort once after a cancellation stage was acknowledged.
    RecoveryAbortFailsOnce,
    /// Fails copied output before the requested commit stage is reached.
    CopyWriteFails,
    /// Publishes during explicit abort while claiming the target is unchanged.
    AbortLies,
    /// Claims an expected conditional rejection cleanup published the request.
    ConditionalAbortReportsPublished,
    /// Rejects basic writer publication before changing the target.
    BasicCommitFails,
    /// Rejects owning writer publication while leaving its recovery session
    /// open.
    OwningCommitFails,
    /// Rejects prepared replacement publication with its recovery session open.
    ReplaceCommitFails,
    /// Removes only the requested directory during recursive deletion.
    RecursiveDeleteLeavesChildren,
    /// Reports recursive deletion as already missing after deleting a present
    /// tree.
    RecursiveDeleteReportsMissing,
    /// Reports non-atomic completion for a required atomic rename.
    AtomicRenameNonAtomic,
    /// Reports non-atomic completion for a required atomic replacement.
    AtomicReplaceNonAtomic,
    /// Reports non-durable completion for a required durable copy.
    DurableFileCopyNonDurable,
    /// Publishes a file copy without the required atomic guarantee.
    AtomicFileCopyNonAtomic,
    /// Publishes a tree without its required atomic guarantee.
    AtomicTreeCopyNonAtomic,
    /// Publishes a tree without its required durability guarantee.
    DurableTreeCopyNonDurable,
    /// Copies the complete tree but omits descendant byte statistics.
    TreeCopyWrongStats,
    /// Overflows the combined file and object counts for a tree copy.
    TreeCopyFileObjectCountsOverflow,
    /// Overflows the combined directory and prefix counts for a tree copy.
    TreeCopyDirectoryPrefixCountsOverflow,
    /// Reports one unexpected symlink in tree-copy statistics.
    TreeCopyExtraSymlinkCount,
    /// Reports non-durable completion for a required durable rename.
    DurableRenameNonDurable,
    /// Publishes the requested destination but reports a different target.
    TempPersistWrongTarget,
    /// Reports non-atomic completion for required temporary persistence.
    AtomicTempPersistNonAtomic,
    /// Ignores temporary-resource parent and affix options.
    TempIgnoresOptions,
    /// Uses a valid suffix but puts the requested temp prefix inside the
    /// basename.
    TempWrongPrefixBasename,
    /// Places the requested prefix in a parent component but not the basename.
    TempPrefixOnlyInParent,
    /// Reuses an occupied temporary path to test lifecycle isolation failures.
    TempReusesLivePath,
    /// Rejects non-empty directory overwrite while allowing an empty target.
    TempNativeDirectoryOverwrite,
    /// Uses object and prefix metadata kinds for stored resources.
    ObjectKinds,
    /// Ignores a stale or current If-Match read condition.
    IgnoreReadIfMatch,
    /// Ignores a non-zero offset for reads within the file.
    IgnoreInteriorReadOffset,
    /// Ignores a stale or current If-None-Match read condition.
    IgnoreReadIfNoneMatch,
    /// Ignores an If-Match write condition.
    IgnoreWriteIfMatch,
    /// Reports atomic replacement but leaves the old destination bytes.
    AtomicReplaceKeepsOldBytes,
    /// Reports durable write success but drops the published bytes.
    DurableWriteDropsBytes,
    /// Returns corrupted bytes instead of rejecting the checksum probe.
    ChecksumIgnoresCorruption,
    /// Returns an ordinary error while cleanup inspects a resource.
    CleanupStatError,
    /// Returns an ordinary error while verifying a completed cleanup deletion.
    CleanupVerifyStatError,
    /// Panics while verifying a completed cleanup deletion.
    CleanupVerifyStatPanic,
    /// Returns an ordinary error while cleanup deletes a resource.
    CleanupDeleteError,
    /// Panics while cleanup deletes a resource.
    CleanupDeletePanic,
}

/// Capability switches used by asynchronous memory fixture profiles.
#[derive(Clone, Copy)]
#[cfg(feature = "async")]
struct AsyncCapabilityProfile {
    core: bool,
    optional: bool,
    create_directory: bool,
    extended: bool,
    atomic_temp_persist: bool,
    read_only: bool,
}

#[cfg(feature = "async")]
impl AsyncCapabilityProfile {
    const NONE: Self = Self {
        core: false,
        optional: false,
        create_directory: false,
        extended: false,
        atomic_temp_persist: false,
        read_only: false,
    };
    const CORE: Self = Self {
        core: true,
        optional: false,
        create_directory: false,
        extended: false,
        atomic_temp_persist: false,
        read_only: false,
    };
    const STANDARD: Self = Self {
        core: true,
        optional: true,
        create_directory: true,
        extended: false,
        atomic_temp_persist: true,
        read_only: false,
    };
    const FALLBACK: Self = Self {
        core: true,
        optional: false,
        create_directory: true,
        extended: false,
        atomic_temp_persist: false,
        read_only: false,
    };
    const PREFIX_DELETE: Self = Self {
        core: true,
        optional: true,
        create_directory: false,
        extended: false,
        atomic_temp_persist: true,
        read_only: false,
    };
    const ALL: Self = Self {
        core: true,
        optional: true,
        create_directory: true,
        extended: true,
        atomic_temp_persist: true,
        read_only: false,
    };
}

#[cfg(feature = "async")]
impl AsyncMemoryFixture {
    /// Creates an isolated asynchronous copy fixture.
    pub fn new() -> Self {
        Self::with_fault(AsyncMemoryFault::None)
    }

    /// Creates a fixture exposing only asynchronous read operations.
    pub fn read_only() -> Self {
        Self::with_configuration_options(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile {
                read_only: true,
                ..AsyncCapabilityProfile::NONE
            },
            "async-memory-read-only-provider",
            FileSystemLimits::unknown(),
            None,
        )
    }

    /// Creates a fixture with a provider-declared limits snapshot.
    pub fn with_limits(limits: FileSystemLimits) -> Self {
        Self::with_configuration_options(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::STANDARD,
            "async-memory-limits-provider",
            limits,
            None,
        )
    }

    /// Creates a fully capable fixture with one fault and explicit limits.
    pub fn with_fault_and_limits(fault: AsyncMemoryFault, limits: FileSystemLimits) -> Self {
        Self::with_configuration_options(
            fault,
            false,
            false,
            AsyncCapabilityProfile::ALL,
            "async-memory-limits-provider",
            limits,
            None,
        )
    }

    /// Creates a bounded fixture that fails one optional observation hook.
    pub fn with_fixture_hook_error_and_limits(hook: FixtureHook, call: usize, limits: FileSystemLimits) -> Self {
        let fixture = Self::with_fault_and_limits(AsyncMemoryFault::None, limits);
        fixture
            .fixture_hook_errors
            .lock()
            .expect("async fixture hook error lock must succeed")
            .fail_at(hook, call);
        fixture
    }

    /// Creates a bounded fixture that fails one indexed file seed.
    pub fn with_file_seed_error_call_and_limits(call: usize, limits: FileSystemLimits) -> Self {
        let mut fixture = Self::with_fault_and_limits(AsyncMemoryFault::None, limits);
        fixture.file_seed_error_call = Some(call);
        fixture
    }

    /// Creates a bounded fixture that fails one indexed path request.
    pub fn with_path_error_call_and_limits(call: usize, limits: FileSystemLimits) -> Self {
        let mut fixture = Self::with_fault_and_limits(AsyncMemoryFault::None, limits);
        fixture.path_error_call = Some(call);
        fixture
    }

    /// Creates a bounded fixture with real cancellation gates enabled.
    pub fn with_cancellation_limits(limits: FileSystemLimits) -> Self {
        let mut fixture = Self::with_limits(limits);
        fixture.supports_cancellation_cases = true;
        fixture
    }

    /// Creates a fixture whose selected conditional case is unavailable.
    pub fn with_conditional_case_unavailable(case: UnavailableScenario) -> Self {
        let mut fixture = Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::ALL,
            "async-memory-contract-provider",
        );
        fixture.unavailable_case = Some(case);
        fixture
    }

    /// Creates an asynchronous fixture with exactly one provider fault.
    pub fn with_fault(fault: AsyncMemoryFault) -> Self {
        Self::with_copy_behavior(fault, true, fault == AsyncMemoryFault::AtomicFileCopyNonAtomic)
    }

    /// Creates a conforming fixture without optional cancellation probes.
    pub fn without_cancellation_cases() -> Self {
        let mut fixture = Self::with_copy_behavior(AsyncMemoryFault::None, false, false);
        fixture.supports_write_cancellation = false;
        fixture
    }

    /// Creates a fixture whose selected write cancellation stage is
    /// unavailable.
    pub fn without_write_cancellation_stage(stage: AsyncWriteCancellationStage) -> Self {
        let mut fixture = Self::new();
        fixture.unavailable_write_stage = Some(stage);
        fixture
    }

    /// Creates a fixture whose selected copy cancellation stage is unavailable.
    pub fn without_copy_cancellation_stage(stage: AsyncCopyCancellationStage) -> Self {
        let mut fixture = Self::new();
        fixture.unavailable_copy_stage = Some(stage);
        fixture
    }

    /// Creates a fixture whose provider completes copy through its native path.
    pub fn with_native_copy() -> Self {
        Self::with_copy_behavior(AsyncMemoryFault::None, false, true)
    }

    /// Creates a fixture without the core read, write, list, and copy
    /// capabilities.
    pub fn without_core_capabilities() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::NONE,
            "async-memory-contract-provider",
        )
    }

    /// Creates a core-capability-free fixture that fails one path request.
    pub fn without_core_capabilities_with_path_error(call: usize) -> Self {
        let mut fixture = Self::without_operation_capabilities();
        fixture.path_error_call = Some(call);
        fixture
    }

    /// Creates a fixture that advertises none of the suite operation
    /// capabilities.
    pub fn without_operation_capabilities() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::NONE,
            "async-memory-contract-provider",
        )
    }

    /// Creates an asynchronous fixture that exposes only core capabilities.
    pub fn without_optional_capabilities() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::CORE,
            "async-memory-contract-provider",
        )
    }

    /// Creates a core-only asynchronous provider whose selected fixture path
    /// call fails.
    pub fn without_optional_capabilities_with_path_error_call(call: usize) -> Self {
        let mut fixture = Self::without_optional_capabilities();
        fixture.path_error_call = Some(call);
        fixture
    }

    /// Creates an asynchronous fixture whose copy uses only the facade
    /// fallback while retaining the ordinary namespace capabilities.
    pub fn fallback_only() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::FALLBACK,
            "async-memory-fallback-provider",
        )
    }

    /// Creates a fallback-only copy fixture with an explicit write limit.
    pub fn fallback_only_with_limits(limits: FileSystemLimits) -> Self {
        Self::fallback_only_with_fault_and_limits(AsyncMemoryFault::None, limits)
    }

    /// Creates a fallback-only copy fixture with a fault and write limit.
    pub fn fallback_only_with_fault_and_limits(fault: AsyncMemoryFault, limits: FileSystemLimits) -> Self {
        Self::with_configuration_options(
            fault,
            false,
            false,
            AsyncCapabilityProfile::FALLBACK,
            "async-memory-fallback-provider",
            limits,
            None,
        )
    }

    /// Creates a conforming fixture whose filesystem and provider identifiers
    /// are identical.
    pub fn with_matching_ids() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::STANDARD,
            "async-memory-contract",
        )
    }

    /// Creates an asynchronous fixture using object and prefix metadata kinds.
    pub fn with_object_kinds() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::ObjectKinds,
            false,
            false,
            AsyncCapabilityProfile::STANDARD,
            "async-memory-object-provider",
        )
    }

    /// Creates an asynchronous fixture supporting recursive prefix deletion
    /// without directory creation.
    pub fn recursive_delete_without_create_directory() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::PREFIX_DELETE,
            "async-memory-prefix-provider",
        )
    }

    /// Creates an asynchronous fixture advertising every capability contract.
    pub fn tree_copy_without_directory_creation() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile {
                create_directory: false,
                ..AsyncCapabilityProfile::ALL
            },
            "async-memory-tree-provider",
        )
    }

    /// Creates a fixture advertising every supported asynchronous capability.
    pub fn with_all_capabilities() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile::ALL,
            "async-memory-all-capabilities-provider",
        )
    }

    /// Creates a provider with temporary resources but without atomic persist.
    pub fn without_atomic_temp_persist() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile {
                atomic_temp_persist: false,
                ..AsyncCapabilityProfile::ALL
            },
            "async-memory-no-atomic-temp-provider",
        )
    }

    /// Creates a fixture that advertises temporary resources but not facade
    /// writes.
    pub fn temp_only() -> Self {
        Self::with_configuration(
            AsyncMemoryFault::None,
            false,
            false,
            AsyncCapabilityProfile {
                core: false,
                optional: false,
                create_directory: false,
                extended: false,
                atomic_temp_persist: true,
                read_only: false,
            },
            "async-memory-temp-only-provider",
        )
    }

    /// Creates a no-atomic-persist fixture with one failing existence probe.
    pub fn without_atomic_temp_persist_with_exists_error_call(call: usize) -> Self {
        let mut fixture = Self::without_atomic_temp_persist();
        fixture.exists_error_call = Some(call);
        fixture
    }

    /// Creates an all-capability fixture that omits one indexed seed hook.
    pub fn with_unavailable_seed_calls(directory_call: Option<usize>, file_call: Option<usize>) -> Self {
        let mut fixture = Self::with_all_capabilities();
        fixture.unavailable_directory_seed_call = directory_call;
        fixture.unavailable_file_seed_call = file_call;
        fixture
    }

    /// Creates a fixture that fails one indexed out-of-band existence probe.
    pub fn with_exists_error_call(call: usize) -> Self {
        let mut fixture = Self::with_all_capabilities();
        fixture.exists_error_call = Some(call);
        fixture
    }

    /// Creates an instrumented cancellation fixture with one existence error.
    pub fn with_cancellation_exists_error_call(call: usize) -> Self {
        let mut fixture = Self::with_fault(AsyncMemoryFault::None);
        fixture.exists_error_call = Some(call);
        fixture
    }

    /// Creates a fixture that fails one indexed temporary-resource creation.
    pub fn with_temp_creation_error_call(call: usize) -> Self {
        let fixture = Self::with_all_capabilities();
        fixture.temp_creation_error_call.store(call, Ordering::Release);
        fixture
    }

    /// Creates a fixture that fails one indexed temporary-resource cleanup.
    pub fn with_temp_cleanup_error_call(call: usize) -> Self {
        let fixture = Self::with_all_capabilities();
        fixture.temp_cleanup_error_call.store(call, Ordering::Release);
        fixture
    }

    /// Creates a fixture that fails one indexed path preparation request.
    pub fn with_path_error_call(call: usize) -> Self {
        let mut fixture = Self::with_all_capabilities();
        fixture.path_error_call = Some(call);
        fixture
    }

    /// Creates a cancellation-capable fixture that fails one path request.
    pub fn with_cancellation_path_error_call(call: usize) -> Self {
        let mut fixture = Self::with_fault(AsyncMemoryFault::None);
        fixture.path_error_call = Some(call);
        fixture
    }

    /// Creates a fixture that fails selected file or directory seed calls.
    pub fn with_seed_error_calls(file_call: Option<usize>, directory_call: Option<usize>) -> Self {
        let mut fixture = Self::with_all_capabilities();
        fixture.file_seed_error_call = file_call;
        fixture.directory_seed_error_call = directory_call;
        fixture
    }

    /// Creates a fixture that fails one indexed optional fixture hook.
    pub fn with_fixture_hook_error(hook: FixtureHook, call: usize) -> Self {
        let fixture = Self::with_all_capabilities();
        fixture
            .fixture_hook_errors
            .lock()
            .expect("async fixture hook error lock must succeed")
            .fail_at(hook, call);
        fixture
    }

    /// Creates a fixture that reports one indexed observation hook as
    /// unsupported.
    pub fn with_unsupported_fixture_hook(hook: FixtureHook, call: usize) -> Self {
        let fixture = Self::with_all_capabilities();
        fixture
            .fixture_hook_errors
            .lock()
            .expect("async fixture hook lock must succeed")
            .mark_unsupported_at(hook, call);
        fixture
    }

    /// Creates a bounded fixture that reports one observation hook as
    /// unsupported.
    pub fn with_unsupported_fixture_hook_and_limits(hook: FixtureHook, call: usize, limits: FileSystemLimits) -> Self {
        let fixture = Self::with_fault_and_limits(AsyncMemoryFault::None, limits);
        fixture
            .fixture_hook_errors
            .lock()
            .expect("async fixture hook lock must succeed")
            .mark_unsupported_at(hook, call);
        fixture
    }

    /// Creates a bounded fixture that fails one indexed reader-open request.
    pub fn with_reader_error_call_and_limits(call: usize, limits: FileSystemLimits) -> Self {
        let fixture = Self::with_fault_and_limits(AsyncMemoryFault::None, limits);
        fixture.read_error_call.store(call, Ordering::Release);
        fixture
    }

    /// Creates an instrumented cancellation fixture with one hook error.
    pub fn with_cancellation_fixture_hook_error(hook: FixtureHook, call: usize) -> Self {
        let fixture = Self::with_fault(AsyncMemoryFault::None);
        fixture
            .fixture_hook_errors
            .lock()
            .expect("async fixture hook error lock must succeed")
            .fail_at(hook, call);
        fixture
    }

    /// Creates a fixture with selected copy and fault behavior.
    fn with_copy_behavior(fault: AsyncMemoryFault, supports_cancellation_cases: bool, native_copy: bool) -> Self {
        Self::with_configuration(
            fault,
            supports_cancellation_cases,
            native_copy,
            AsyncCapabilityProfile::ALL,
            "async-memory-contract-provider",
        )
    }

    /// Creates a fixture with selected capabilities and copy behavior.
    fn with_configuration(
        fault: AsyncMemoryFault,
        supports_cancellation_cases: bool,
        native_copy: bool,
        capabilities: AsyncCapabilityProfile,
        provider_id: &'static str,
    ) -> Self {
        Self::with_configuration_options(
            fault,
            supports_cancellation_cases,
            native_copy,
            capabilities,
            provider_id,
            FileSystemLimits::unknown(),
            None,
        )
    }

    /// Creates a fixture with all provider configuration knobs explicit.
    fn with_configuration_options(
        fault: AsyncMemoryFault,
        supports_cancellation_cases: bool,
        native_copy: bool,
        capabilities: AsyncCapabilityProfile,
        provider_id: &'static str,
        limits: FileSystemLimits,
        unavailable_case: Option<UnavailableScenario>,
    ) -> Self {
        let stage = Arc::new(Mutex::new(AsyncCopyCancellationStage::NativeAttempt));
        let copy_gate = Arc::new(Mutex::new(CopyGate::new()));
        let write_gate = Arc::new(Mutex::new(WriteGate::new()));
        let writer_abort_release = Arc::new(AtomicBool::new(true));
        let writer_abort_calls = Arc::new(AtomicUsize::new(0));
        let entries = Arc::new(Mutex::new(HashMap::new()));
        let versions = Arc::new(Mutex::new(HashMap::new()));
        let path_calls = Arc::new(AtomicUsize::new(0));
        let temp_creation_calls = Arc::new(AtomicUsize::new(0));
        let temp_creation_error_call = Arc::new(AtomicUsize::new(usize::MAX));
        let temp_cleanup_calls = Arc::new(AtomicUsize::new(0));
        let temp_cleanup_error_call = Arc::new(AtomicUsize::new(usize::MAX));
        let cleanup_stat_panics = Arc::new(AtomicBool::new(false));
        let read_requests = Arc::new(Mutex::new(Vec::new()));
        let reader_calls = Arc::new(AtomicUsize::new(0));
        let read_error_call = Arc::new(AtomicUsize::new(usize::MAX));
        let rename_calls = Arc::new(AtomicUsize::new(0));
        let file_system = AsyncFileSystem::from_spi(AsyncMemorySpi {
            stage: Arc::clone(&stage),
            copy_gate: Arc::clone(&copy_gate),
            write_gate: Arc::clone(&write_gate),
            writer_abort_release: Arc::clone(&writer_abort_release),
            writer_abort_calls: Arc::clone(&writer_abort_calls),
            entries: Arc::clone(&entries),
            versions: Arc::clone(&versions),
            fault,
            native_copy,
            core_capabilities: capabilities.core,
            optional_capabilities: capabilities.optional,
            create_directory_capability: capabilities.create_directory,
            extended_capabilities: capabilities.extended,
            atomic_temp_persist: capabilities.atomic_temp_persist,
            provider_id,
            limits,
            read_only: capabilities.read_only,
            temp_creation_calls: Arc::clone(&temp_creation_calls),
            temp_creation_error_call: Arc::clone(&temp_creation_error_call),
            temp_cleanup_calls: Arc::clone(&temp_cleanup_calls),
            temp_cleanup_error_call: Arc::clone(&temp_cleanup_error_call),
            cleanup_stat_panics: Arc::clone(&cleanup_stat_panics),
            read_requests: Arc::clone(&read_requests),
            reader_calls: Arc::clone(&reader_calls),
            read_error_call: Arc::clone(&read_error_call),
            rename_calls: Arc::clone(&rename_calls),
            stat_calls: AtomicUsize::new(0),
        })
        .expect("async memory SPI properties must be valid");
        Self {
            file_system,
            fault,
            stage,
            copy_gate,
            write_gate,
            writer_abort_release,
            writer_abort_calls,
            entries,
            versions,
            supports_cancellation_cases,
            supports_write_cancellation: true,
            unavailable_copy_stage: None,
            unavailable_write_stage: None,
            path_calls,
            teardown_calls: AtomicUsize::new(0),
            limits,
            unavailable_case,
            invalid_probe_path: None,
            path_error_call: None,
            seed_file_calls: Arc::new(AtomicUsize::new(0)),
            seed_directory_calls: Arc::new(AtomicUsize::new(0)),
            unavailable_file_seed_call: None,
            unavailable_directory_seed_call: None,
            file_seed_error_call: None,
            directory_seed_error_call: None,
            exists_calls: Arc::new(AtomicUsize::new(0)),
            exists_error_call: None,
            fixture_hook_errors: Arc::new(Mutex::new(FixtureHookErrorPlan::default())),
            temp_creation_calls,
            temp_creation_error_call,
            temp_cleanup_calls,
            temp_cleanup_error_call,
            cleanup_stat_panics,
            read_requests,
            reader_calls,
            read_error_call,
            rename_calls,
        }
    }

    /// Reports whether a write probe still owns an armed gate.
    #[must_use]
    #[inline]
    pub fn write_cancellation_is_armed(&self) -> bool {
        self.write_gate.lock().expect("write gate lock").is_armed()
    }

    /// Counts attempts to disarm the copy cancellation gate.
    pub fn copy_cancellation_disarm_calls(&self) -> usize {
        self.copy_gate.lock().expect("async copy gate lock").disarm_calls
    }

    /// Counts attempts to disarm the write cancellation gate.
    pub fn write_cancellation_disarm_calls(&self) -> usize {
        self.write_gate.lock().expect("write gate lock").disarm_calls
    }

    /// Reports whether the armed write provider stage was reached.
    pub fn write_cancellation_stage_reached(&self) -> bool {
        self.write_gate.lock().expect("write gate lock").stage_reached()
    }

    /// Delays one write probe acknowledgement after its provider gate is
    /// reached.
    pub fn delay_next_write_cancellation_acknowledgement(&self) {
        self.write_gate
            .lock()
            .expect("write gate lock")
            .delay_next_acknowledgement = true;
    }

    /// Suspends provider writer aborts until `release_writer_abort` is called.
    pub fn suspend_writer_abort(&self) {
        self.writer_abort_calls.store(0, Ordering::Release);
        self.writer_abort_release.store(false, Ordering::Release);
    }

    /// Releases suspended provider writer aborts.
    pub fn release_writer_abort(&self) {
        self.writer_abort_release.store(true, Ordering::Release);
    }

    /// Returns the number of provider writer abort attempts.
    #[must_use]
    pub fn writer_abort_calls(&self) -> usize {
        self.writer_abort_calls.load(Ordering::Acquire)
    }

    /// Counts polls of the write cancellation acknowledgement probe.
    pub fn write_acknowledgement_polls(&self) -> usize {
        self.write_gate.lock().expect("write gate lock").acknowledgement_polls()
    }

    /// Reports whether the copy cancellation gate remains armed.
    pub fn copy_cancellation_is_armed(&self) -> bool {
        self.copy_gate.lock().expect("async copy gate lock").armed
    }

    /// Delays one copy probe acknowledgement after its provider gate is
    /// reached.
    pub fn delay_next_copy_cancellation_acknowledgement(&self) {
        self.copy_gate
            .lock()
            .expect("async copy gate lock")
            .delay_next_acknowledgement = true;
    }

    /// Reports whether the copy provider stage was reached.
    pub fn copy_cancellation_stage_reached(&self) -> bool {
        self.copy_gate.lock().expect("async copy gate lock").ever_reached
    }

    /// Counts polls of the copy cancellation acknowledgement probe.
    pub fn copy_acknowledgement_polls(&self) -> usize {
        self.copy_gate
            .lock()
            .expect("async copy gate lock")
            .acknowledgement_polls
    }

    /// Returns stages acknowledged by the provider's actual write gate.
    #[inline]
    pub fn write_cancellation_stages(&self) -> Vec<AsyncWriteCancellationStage> {
        self.write_gate.lock().expect("write gate lock").observed.clone()
    }

    /// Returns whether the fixture namespace contains no resources.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries
            .lock()
            .expect("async memory state lock must succeed")
            .is_empty()
    }

    /// Returns how many times the fixture teardown hook has been invoked.
    #[must_use]
    #[inline]
    pub fn teardown_call_count(&self) -> usize {
        self.teardown_calls.load(Ordering::Relaxed)
    }

    /// Returns provider reader requests as offset/length pairs for contract
    /// self-tests.
    pub fn read_requests(&self) -> Vec<RecordedReadRequest> {
        self.read_requests
            .lock()
            .expect("async read request lock must succeed")
            .clone()
    }

    /// Returns how many calls reached the provider's rename SPI primitive.
    #[must_use]
    #[inline]
    pub fn rename_spi_call_count(&self) -> usize {
        self.rename_calls.load(Ordering::Relaxed)
    }

    /// Returns how many contract paths the suite requested from this fixture.
    #[must_use]
    #[inline]
    pub fn path_call_count(&self) -> usize {
        self.path_calls.load(Ordering::Relaxed)
    }

    /// Returns how many file-seed operations contract checks requested.
    #[must_use]
    #[inline]
    pub fn seed_file_call_count(&self) -> usize {
        self.seed_file_calls.load(Ordering::Relaxed)
    }

    /// Returns how many directory-seed operations contract checks requested.
    #[must_use]
    #[inline]
    pub fn seed_directory_call_count(&self) -> usize {
        self.seed_directory_calls.load(Ordering::Relaxed)
    }

    /// Returns how many independent existence observations contract checks
    /// requested.
    #[must_use]
    #[inline]
    pub fn exists_call_count(&self) -> usize {
        self.exists_calls.load(Ordering::Relaxed)
    }

    /// Returns how many temporary-resource creation requests the fixture
    /// handled.
    #[must_use]
    #[inline]
    pub fn temp_creation_call_count(&self) -> usize {
        self.temp_creation_calls.load(Ordering::Relaxed)
    }

    /// Returns how many times contract checks invoked the selected fixture
    /// hook.
    #[must_use]
    #[inline]
    pub fn fixture_hook_call_count(&self, hook: FixtureHook) -> usize {
        self.fixture_hook_errors
            .lock()
            .expect("fixture hook error lock must succeed")
            .call_count(hook)
    }

    /// Injects an incompatible logical path into one selected negative probe.
    pub fn with_invalid_probe_path(mut self, suffix: &'static str) -> Self {
        self.invalid_probe_path = Some(suffix);
        self
    }

    /// Toggles a stat panic that can be activated after a contract body.
    pub fn set_cleanup_stat_panics(&self, panics: bool) {
        self.cleanup_stat_panics.store(panics, Ordering::Release);
    }

    fn fixture_hook_fails(&self, hook: FixtureHook) -> bool {
        self.fixture_hook_errors
            .lock()
            .expect("async fixture hook error lock must succeed")
            .should_fail(hook)
    }

    fn fixture_hook_unsupported(&self, hook: FixtureHook) -> bool {
        self.fixture_hook_errors
            .lock()
            .expect("async fixture hook lock must succeed")
            .should_be_unsupported(hook)
    }
}

#[cfg(feature = "async")]
impl AsyncFileSystemFixture for AsyncMemoryFixture {
    /// Reads the entire isolated model without calling the facade.
    fn snapshot_namespace_paths(&self) -> FixtureFuture<'_, FixtureSupport<Vec<Path>>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::Snapshot) {
                return Err(FixtureError::new("injected namespace snapshot failure"));
            }
            let entries = self.entries.lock().expect("async memory state lock");
            let paths = entries
                .keys()
                .map(|key| Path::parse(key).map_err(|error| FixtureError::with_source("invalid stored path", error)))
                .collect::<FixtureResult<Vec<_>>>()?;
            Ok(FixtureSupport::Supported(paths))
        })
    }

    fn prepare_read<'a>(
        &'a self,
        scenario: testkit::ReadScenario,
        relative: &'a str,
        bytes: &'a [u8],
    ) -> FixtureFuture<'a, testkit::FixturePreparation<Path>> {
        Box::pin(async move {
            let unavailable = self.unavailable_case;
            let excluded = match scenario {
                testkit::ReadScenario::IfMatchCurrent | testkit::ReadScenario::IfMatchStale => {
                    unavailable == Some(UnavailableScenario::ReadIfMatch)
                }
                testkit::ReadScenario::IfNoneMatchCurrent | testkit::ReadScenario::IfNoneMatchStale => {
                    unavailable == Some(UnavailableScenario::ReadIfNoneMatch)
                }
                _ => false,
            };
            if excluded {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "selected read scenario preparation is unavailable".to_owned(),
                });
            }
            let prepared = if scenario == testkit::ReadScenario::ChecksumCorruption {
                self.checksum_failure_case(relative).await?
            } else {
                self.seed_file(relative, bytes).await?
            };
            Ok(match prepared {
                FixtureSupport::Supported(path) => testkit::FixturePreparation::Ready(path),
                FixtureSupport::Unsupported => testkit::FixturePreparation::Unavailable {
                    reason: "independent read setup is unavailable".to_owned(),
                },
            })
        })
    }

    fn file_system(&self) -> &AsyncFileSystem {
        &self.file_system
    }

    fn copy_fallback_only(&self) -> bool {
        self.file_system.properties().info().provider_id() == "async-memory-fallback-provider"
    }

    fn path(&self, relative: &str) -> FixtureResult<Path> {
        let call = self.path_calls.fetch_add(1, Ordering::Relaxed) + 1;
        if self.path_error_call == Some(call) {
            return Err(FixtureError::new("injected fixture path failure"));
        }
        if self.invalid_probe_path.is_some_and(|suffix| relative.ends_with(suffix)) {
            return Path::parse_literal("/invalid-probe-path")
                .map_err(|error| FixtureError::with_source("probe path", error));
        }
        MemoryFixture::path_for(relative)
    }

    /// Prepares fresh requests independently, including explicit absence
    /// conditions.
    fn prepare_copy<'a>(
        &'a self,
        scenario: testkit::CopyScenario,
        source_relative: &'a str,
        target_relative: &'a str,
        bytes: &'a [u8],
    ) -> FixtureFuture<'a, testkit::FixturePreparation<testkit::CopyFixtureCase>> {
        Box::pin(async move {
            if scenario == testkit::CopyScenario::Conflict
                && self.unavailable_case == Some(UnavailableScenario::CopyOverwrite)
            {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "copy conflict setup unavailable".to_owned(),
                });
            }
            if scenario == testkit::CopyScenario::ServerSide {
                if self.unavailable_case == Some(UnavailableScenario::Capability(FileSystemCapability::ServerSideCopy))
                {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "server-side copy setup unavailable".to_owned(),
                    });
                }
                return Ok(
                    match self.copy_fast_path_case(qfs::copy::CopyMethod::ServerSide).await? {
                        FixtureSupport::Supported(case) => testkit::FixturePreparation::Ready(case),
                        FixtureSupport::Unsupported => testkit::FixturePreparation::Unavailable {
                            reason: "fixture has no server-side copy case".to_owned(),
                        },
                    },
                );
            }
            let required = match scenario {
                testkit::CopyScenario::AtomicFile => Some(FileSystemCapability::AtomicFileCopy),
                testkit::CopyScenario::AtomicTree => Some(FileSystemCapability::AtomicTreeCopy),
                testkit::CopyScenario::DurableTree => Some(FileSystemCapability::DurableTreeCopy),
                testkit::CopyScenario::DurableFile => Some(FileSystemCapability::DurableFileCopy),
                _ => None,
            };
            if required
                .is_some_and(|capability| self.unavailable_case == Some(UnavailableScenario::Capability(capability)))
            {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "strong file-copy setup unavailable".to_owned(),
                });
            }
            if matches!(
                scenario,
                testkit::CopyScenario::AtomicTree | testkit::CopyScenario::DurableTree
            ) {
                if self.unavailable_case == Some(UnavailableScenario::CopyTree) {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "tree copy setup unavailable".to_owned(),
                    });
                }
                let FixtureSupport::Supported(source) = self.seed_empty_directory(source_relative).await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "tree root setup unavailable".to_owned(),
                    });
                };
                let sub_relative = format!("{source_relative}/sub");
                if matches!(
                    self.seed_empty_directory(&sub_relative).await?,
                    FixtureSupport::Unsupported
                ) {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "tree subdirectory setup unavailable".to_owned(),
                    });
                }
                let child_relative = format!("{source_relative}/sub/child");
                if matches!(
                    self.seed_file(&child_relative, bytes).await?,
                    FixtureSupport::Unsupported
                ) {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "tree child setup unavailable".to_owned(),
                    });
                }
                let target = self.path(target_relative)?;
                let options = if scenario == testkit::CopyScenario::AtomicTree {
                    qfs::copy::CopyOptions::tree().with_atomicity(qfs::metadata::AtomicityRequirement::Required)
                } else {
                    qfs::copy::CopyOptions::tree().with_durability(qfs::metadata::DurabilityRequirement::Required)
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::CopyFixtureCase::new(
                    source, target, options,
                )));
            }
            let FixtureSupport::Supported(source) = self.seed_file(source_relative, bytes).await? else {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "copy source seed unavailable".to_owned(),
                });
            };
            let target = if scenario == testkit::CopyScenario::Conflict {
                let FixtureSupport::Supported(target) = self.seed_file(target_relative, b"existing").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "copy conflict target seed unavailable".to_owned(),
                    });
                };
                target
            } else {
                self.path(target_relative)?
            };
            let options = match scenario {
                testkit::CopyScenario::AtomicFile => {
                    qfs::copy::CopyOptions::file().with_atomicity(qfs::metadata::AtomicityRequirement::Required)
                }
                testkit::CopyScenario::DurableFile => {
                    qfs::copy::CopyOptions::file().with_durability(qfs::metadata::DurabilityRequirement::Required)
                }
                _ => qfs::copy::CopyOptions::file(),
            };
            Ok(testkit::FixturePreparation::Ready(testkit::CopyFixtureCase::new(
                source, target, options,
            )))
        })
    }

    fn prepare_delete<'a>(
        &'a self,
        scenario: testkit::DeleteScenario,
        relative: &'a str,
        bytes: &'a [u8],
    ) -> FixtureFuture<'a, testkit::FixturePreparation<Path>> {
        Box::pin(async move {
            if scenario == testkit::DeleteScenario::IfMatch
                && self.unavailable_case == Some(UnavailableScenario::DeleteIfMatch)
            {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "conditional delete setup unavailable".to_owned(),
                });
            }
            Ok(match self.seed_file(relative, bytes).await? {
                FixtureSupport::Supported(path) => testkit::FixturePreparation::Ready(path),
                FixtureSupport::Unsupported => testkit::FixturePreparation::Unavailable {
                    reason: "delete seed unavailable".to_owned(),
                },
            })
        })
    }

    fn prepare_write<'a>(
        &'a self,
        scenario: testkit::WriteScenario,
        relative: &'a str,
        bytes: &'a [u8],
    ) -> FixtureFuture<'a, testkit::FixturePreparation<testkit::WriteFixtureCase>> {
        Box::pin(async move {
            let unavailable = self.unavailable_case;
            if scenario == testkit::WriteScenario::IfAbsent && unavailable == Some(UnavailableScenario::WriteIfAbsent) {
                return Ok(testkit::FixturePreparation::Unavailable {
                    reason: "fixture cannot prepare If-Absent case".to_owned(),
                });
            }
            if scenario == testkit::WriteScenario::IfMatch {
                if unavailable == Some(UnavailableScenario::WriteIfMatch) {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "fixture cannot prepare If-Match case".to_owned(),
                    });
                }
                let FixtureSupport::Supported(path) = self.seed_file(relative, b"a").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "conditional seed unavailable".to_owned(),
                    });
                };
                let FixtureSupport::Supported(version) = self.resource_version(&path).await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "conditional version unavailable".to_owned(),
                    });
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    path,
                    bytes.to_vec(),
                    WriteOptions::default().with_precondition(WritePrecondition::IfMatch(version)),
                )));
            }
            if scenario == testkit::WriteScenario::Replace {
                let FixtureSupport::Supported(path) = self.seed_file(relative, b"previous contents").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "replacement seed unavailable".to_owned(),
                    });
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    path,
                    bytes.to_vec(),
                    qfs::write::WriteOptions::default(),
                )));
            }
            if scenario == testkit::WriteScenario::CreateConflict {
                let FixtureSupport::Supported(path) = self.seed_file(relative, b"a").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "creation conflict seed unavailable".to_owned(),
                    });
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    path,
                    bytes.to_vec(),
                    qfs::write::WriteOptions::default().with_disposition(qfs::write::WriteDisposition::CreateNew),
                )));
            }
            if scenario == testkit::WriteScenario::Append {
                let FixtureSupport::Supported(path) = self.seed_file(relative, b"before").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "append seed unavailable".to_owned(),
                    });
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    path,
                    bytes.to_vec(),
                    qfs::write::WriteOptions::default().with_disposition(qfs::write::WriteDisposition::Append),
                )));
            }
            if scenario == testkit::WriteScenario::AtomicReplace {
                let FixtureSupport::Supported(path) = self.seed_file(relative, b"a").await? else {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "atomic replacement seed unavailable".to_owned(),
                    });
                };
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    path,
                    bytes.to_vec(),
                    qfs::write::WriteOptions::default().with_atomicity(qfs::metadata::AtomicityRequirement::Required),
                )));
            }
            if scenario == testkit::WriteScenario::Durable {
                return Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                    self.path(relative)?,
                    bytes.to_vec(),
                    qfs::write::WriteOptions::default()
                        .with_disposition(qfs::write::WriteDisposition::CreateNew)
                        .with_durability(qfs::metadata::DurabilityRequirement::Required),
                )));
            }
            let options = match scenario {
                testkit::WriteScenario::Create | testkit::WriteScenario::Abort => {
                    WriteOptions::default().with_disposition(WriteDisposition::CreateNew)
                }
                testkit::WriteScenario::IfAbsent => {
                    WriteOptions::default().with_precondition(WritePrecondition::IfAbsent)
                }
                _ => {
                    return Ok(testkit::FixturePreparation::Unavailable {
                        reason: "write scenario preparation unavailable".to_owned(),
                    });
                }
            };
            Ok(testkit::FixturePreparation::Ready(testkit::WriteFixtureCase::new(
                self.path(relative)?,
                bytes.to_vec(),
                options,
            )))
        })
    }

    fn seed_file<'a>(&'a self, relative: &'a str, bytes: &'a [u8]) -> FixtureFuture<'a, FixtureSupport<Path>> {
        Box::pin(async move {
            let call = self.seed_file_calls.fetch_add(1, Ordering::Relaxed) + 1;
            if self.file_seed_error_call == Some(call) {
                return Err(FixtureError::new("injected file seed failure"));
            }
            if self.unavailable_file_seed_call == Some(call) {
                return Ok(FixtureSupport::Unsupported);
            }
            let path = self.path(relative)?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(path.as_str().to_owned(), Entry::File(bytes.to_vec()));
            bump_version(&self.versions, &path);
            Ok(FixtureSupport::Supported(path))
        })
    }

    fn read_file<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<Vec<u8>>> {
        Box::pin(async move {
            if self.fault == AsyncMemoryFault::TempReadHookUnsupported {
                return Ok(FixtureSupport::Unsupported);
            }
            if self.fixture_hook_fails(FixtureHook::ReadFile) {
                return Err(FixtureError::new("injected file observation failure"));
            }
            if self.fixture_hook_unsupported(FixtureHook::ReadFile) {
                return Ok(FixtureSupport::Unsupported);
            }
            let entry = self
                .entries
                .lock()
                .expect("async memory state lock must succeed")
                .get(path.as_str())
                .cloned();
            Ok(match entry {
                Some(Entry::File(bytes)) => FixtureSupport::Supported(bytes),
                Some(Entry::Directory | Entry::Symlink) | None => FixtureSupport::Unsupported,
            })
        })
    }

    fn exists_out_of_band<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<bool>> {
        Box::pin(async move {
            let call = self.exists_calls.fetch_add(1, Ordering::Relaxed) + 1;
            if self.exists_error_call == Some(call) {
                return Err(FixtureError::new("injected existence observation failure"));
            }
            if self.fixture_hook_fails(FixtureHook::Exists) {
                return Err(FixtureError::new("injected existence observation hook failure"));
            }
            if self.fixture_hook_unsupported(FixtureHook::Exists) {
                return Ok(FixtureSupport::Unsupported);
            }
            Ok(FixtureSupport::Supported(
                self.entries
                    .lock()
                    .expect("async memory state lock must succeed")
                    .contains_key(path.as_str()),
            ))
        })
    }

    fn write_file_out_of_band<'a>(&'a self, path: &'a Path, bytes: &'a [u8]) -> FixtureFuture<'a, FixtureSupport<()>> {
        Box::pin(async move {
            if self.fault == AsyncMemoryFault::TempWriteHookUnsupported {
                return Ok(FixtureSupport::Unsupported);
            }
            if self.fixture_hook_fails(FixtureHook::WriteFile) {
                return Err(FixtureError::new("injected out-of-band write failure"));
            }
            if self.fixture_hook_unsupported(FixtureHook::WriteFile) {
                return Ok(FixtureSupport::Unsupported);
            }
            let mut entries = self.entries.lock().expect("async memory state lock must succeed");
            let mut current = path.as_str();
            while let Some((parent, _)) = current.rsplit_once('/') {
                if parent.is_empty() {
                    break;
                }
                entries.entry(parent.to_owned()).or_insert(Entry::Directory);
                current = parent;
            }
            entries.insert(path.as_str().to_owned(), Entry::File(bytes.to_vec()));
            bump_version(&self.versions, path);
            Ok(FixtureSupport::Supported(()))
        })
    }

    fn resource_version<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<ResourceVersion>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::ResourceVersion) {
                return Err(FixtureError::new("injected resource version failure"));
            }
            let version = self
                .entries
                .lock()
                .expect("async memory state lock must succeed")
                .contains_key(path.as_str());
            Ok(if version {
                FixtureSupport::Supported(current_version(&self.versions, path))
            } else {
                FixtureSupport::Unsupported
            })
        })
    }

    fn stale_resource_version<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<ResourceVersion>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::StaleResourceVersion) {
                return Err(FixtureError::new("injected stale version failure"));
            }
            let exists = self
                .entries
                .lock()
                .expect("async memory state lock must succeed")
                .contains_key(path.as_str());
            Ok(if exists {
                FixtureSupport::Supported(stale_version(&self.versions, path))
            } else {
                FixtureSupport::Unsupported
            })
        })
    }

    fn checksum_failure_case<'a>(&'a self, relative: &'a str) -> FixtureFuture<'a, FixtureSupport<Path>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::ChecksumFailureCase) {
                return Err(FixtureError::new("injected checksum setup failure"));
            }
            let path = self.path(relative)?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(path.as_str().to_owned(), Entry::File(b"checksum bytes".to_vec()));
            bump_version(&self.versions, &path);
            Ok(FixtureSupport::Supported(path))
        })
    }

    fn teardown(&self) -> FixtureFuture<'_, ()> {
        Box::pin(async move {
            self.teardown_calls.fetch_add(1, Ordering::Relaxed);
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .clear();
            Ok(())
        })
    }

    fn seed_empty_directory<'a>(&'a self, relative: &'a str) -> FixtureFuture<'a, FixtureSupport<Path>> {
        Box::pin(async move {
            let call = self.seed_directory_calls.fetch_add(1, Ordering::Relaxed) + 1;
            if self.directory_seed_error_call == Some(call) {
                return Err(FixtureError::new("injected directory seed failure"));
            }
            if self.unavailable_directory_seed_call == Some(call) {
                return Ok(FixtureSupport::Unsupported);
            }
            let path = self.path(relative)?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(path.as_str().to_owned(), Entry::Directory);
            Ok(FixtureSupport::Supported(path))
        })
    }

    fn seed_symlink<'a>(&'a self, relative: &'a str) -> FixtureFuture<'a, FixtureSupport<Path>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::SeedSymlink) {
                return Err(FixtureError::new("injected symlink setup failure"));
            }
            let path = self.path(relative)?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(path.as_str().to_owned(), Entry::Symlink);
            Ok(FixtureSupport::Supported(path))
        })
    }

    fn copy_fast_path_case<'a>(&'a self, method: CopyMethod) -> FixtureFuture<'a, FixtureSupport<CopyFixtureCase>> {
        Box::pin(async move {
            if self.fixture_hook_fails(FixtureHook::CopyFastPathCase) {
                return Err(FixtureError::new("injected fast-path case preparation failure"));
            }
            if method != CopyMethod::ServerSide {
                return Ok(FixtureSupport::Unsupported);
            }
            let source = self.path("async-server-side-copy-source")?;
            let target = self.path("async-server-side-copy-target")?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(source.as_str().to_owned(), Entry::File(b"server-side".to_vec()));
            Ok(FixtureSupport::Supported(CopyFixtureCase::new(
                source,
                target,
                CopyOptions::file().with_server_side(ServerSidePreference::Require),
            )))
        })
    }

    fn prepare_write_cancellation<'a>(
        &'a self,
        stage: AsyncWriteCancellationStage,
        relative: &'a str,
    ) -> FixtureFuture<'a, FixtureSupport<Box<dyn WriteCancellationProbe>>> {
        Box::pin(async move {
            if !self.supports_write_cancellation || self.unavailable_write_stage == Some(stage) {
                return Ok(FixtureSupport::Unsupported);
            }
            let path = self.path(relative)?;
            {
                let mut gate = self.write_gate.lock().expect("write gate lock");
                gate.arm(stage);
                gate.never_acknowledges = self.fault == AsyncMemoryFault::WriteCancelNeverAcknowledges;
            }
            let mut bytes = b"write cancellation bytes".to_vec();
            if let Some(maximum) = self.limits.max_write_bytes().maximum() {
                bytes.truncate(maximum.min(bytes.len() as u64) as usize);
            }
            let case = AsyncWriteFixtureCase::new(path, bytes, Default::default());
            let probe: Box<dyn WriteCancellationProbe> = Box::new(AsyncMemoryWriteCancellationProbe {
                case,
                gate: Arc::clone(&self.write_gate),
                entries: Arc::clone(&self.entries),
                case_panics: matches!(
                    self.fault,
                    AsyncMemoryFault::CancellationCasePanics | AsyncMemoryFault::CancellationCasePanicsAndDisarmFails
                ),
                fault: match self.fault {
                    AsyncMemoryFault::WriteCancelObserveFails => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::Observe)
                    }
                    AsyncMemoryFault::WriteCancelAcknowledgeFails => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::Acknowledge)
                    }
                    AsyncMemoryFault::WriteCancelAcceptedBytesFails => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::AcceptedBytes)
                    }
                    AsyncMemoryFault::WriteCancelNeverAcknowledges => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::NeverAcknowledges)
                    }
                    AsyncMemoryFault::WriteCancelDisarmFails => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::Disarm)
                    }
                    AsyncMemoryFault::CancellationCasePanicsAndDisarmFails => {
                        Some(super::async_memory_write_cancellation_probe::ProbeFault::Disarm)
                    }
                    _ => None,
                },
            });
            Ok(FixtureSupport::Supported(probe))
        })
    }

    fn prepare_copy_cancellation<'a>(
        &'a self,
        stage: AsyncCopyCancellationStage,
        relative: &'a str,
    ) -> FixtureFuture<'a, FixtureSupport<Box<dyn CopyCancellationProbe>>> {
        Box::pin(async move {
            if !self.supports_cancellation_cases || self.unavailable_copy_stage == Some(stage) {
                return Ok(FixtureSupport::Unsupported);
            }
            *self.stage.lock().expect("async stage lock must succeed") = stage;
            let mut gate = self.copy_gate.lock().expect("async copy gate lock must succeed");
            gate.arm(stage);
            gate.fail_acknowledgement = self.fault == AsyncMemoryFault::CopyCancelAcknowledgeFails;
            gate.never_acknowledges = self.fault == AsyncMemoryFault::CopyCancelNeverAcknowledges;
            gate.fail_disarm = matches!(
                self.fault,
                AsyncMemoryFault::CopyCancelDisarmFails | AsyncMemoryFault::CancellationCasePanicsAndDisarmFails
            );
            drop(gate);
            let source_relative = format!("{relative}-source");
            let target_relative = format!("{relative}-target");
            let source = self.path(&source_relative)?;
            let target = self.path(&target_relative)?;
            self.entries
                .lock()
                .expect("async memory state lock must succeed")
                .insert(source.as_str().to_owned(), Entry::File(b"copy bytes".to_vec()));
            let probe: Box<dyn CopyCancellationProbe> = Box::new(AsyncMemoryCopyCancellationProbe {
                case: AsyncCopyFixtureCase::new(source, target, CopyOptions::default()),
                gate: Arc::clone(&self.copy_gate),
                case_panics: matches!(
                    self.fault,
                    AsyncMemoryFault::CancellationCasePanics | AsyncMemoryFault::CancellationCasePanicsAndDisarmFails
                ),
            });
            Ok(FixtureSupport::Supported(probe))
        })
    }
}

#[cfg(feature = "async")]
fn bump_version(versions: &Arc<Mutex<HashMap<String, u64>>>, path: &Path) {
    let mut versions = versions.lock().expect("async memory version lock must succeed");
    let version = versions.entry(path.as_str().to_owned()).or_insert(0);
    *version = version.saturating_add(1);
}

#[cfg(feature = "async")]
fn current_version(versions: &Arc<Mutex<HashMap<String, u64>>>, path: &Path) -> ResourceVersion {
    let version = versions
        .lock()
        .expect("async memory version lock must succeed")
        .get(path.as_str())
        .copied()
        .unwrap_or(1);
    ResourceVersion::new(format!("v{version}"))
}

#[cfg(feature = "async")]
fn stale_version(versions: &Arc<Mutex<HashMap<String, u64>>>, path: &Path) -> ResourceVersion {
    let version = versions
        .lock()
        .expect("async memory version lock must succeed")
        .get(path.as_str())
        .copied()
        .unwrap_or(1);
    if version <= 1 {
        ResourceVersion::new("stale-v0")
    } else {
        ResourceVersion::new(format!("v{}", version - 1))
    }
}

#[cfg(feature = "async")]
struct AsyncMemorySpi {
    stage: Arc<Mutex<AsyncCopyCancellationStage>>,
    copy_gate: Arc<Mutex<CopyGate>>,
    write_gate: Arc<Mutex<WriteGate>>,
    writer_abort_release: Arc<AtomicBool>,
    writer_abort_calls: Arc<AtomicUsize>,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    versions: Arc<Mutex<HashMap<String, u64>>>,
    fault: AsyncMemoryFault,
    native_copy: bool,
    core_capabilities: bool,
    optional_capabilities: bool,
    create_directory_capability: bool,
    extended_capabilities: bool,
    atomic_temp_persist: bool,
    provider_id: &'static str,
    limits: FileSystemLimits,
    read_only: bool,
    temp_creation_calls: Arc<AtomicUsize>,
    temp_creation_error_call: Arc<AtomicUsize>,
    temp_cleanup_calls: Arc<AtomicUsize>,
    temp_cleanup_error_call: Arc<AtomicUsize>,
    cleanup_stat_panics: Arc<AtomicBool>,
    read_requests: Arc<Mutex<Vec<RecordedReadRequest>>>,
    reader_calls: Arc<AtomicUsize>,
    read_error_call: Arc<AtomicUsize>,
    rename_calls: Arc<AtomicUsize>,
    stat_calls: AtomicUsize,
}

#[cfg(feature = "async")]
impl AsyncMemorySpi {
    /// Reads the currently selected pending stage.
    #[inline]
    fn stage(&self) -> AsyncCopyCancellationStage {
        *self.stage.lock().expect("async stage lock must succeed")
    }

    /// Returns whether a cancellation probe currently controls this stage.
    #[must_use]
    #[inline]
    fn gate_controls(&self, stage: AsyncCopyCancellationStage) -> bool {
        self.copy_gate
            .lock()
            .expect("async copy gate lock must succeed")
            .controls(stage)
    }

    /// Returns the fixed provider identity for a opened handle.
    fn info(path: &Path) -> OpenedFileInfo {
        OpenedFileInfo::new(
            FileSystemId::new("async-memory-contract").expect("async provider id must be valid"),
            path.clone(),
        )
    }

    /// Returns the safe error used by unused methods.
    fn unused(operation: FsOperation) -> FsError {
        FsError::new(
            FsErrorKind::UnsupportedOperation,
            operation,
            "unused async memory SPI operation",
        )
    }
}

#[cfg(feature = "async")]
impl AsyncFileSystemSpi for AsyncMemorySpi {
    fn properties(&self) -> ProviderProperties {
        let mut capabilities = FileSystemCapabilities::new();
        if self.optional_capabilities {
            capabilities = capabilities
                .with_guaranteed(FileSystemCapability::Delete)
                .with_guaranteed(FileSystemCapability::Rename)
                .with_guaranteed(FileSystemCapability::TempFile)
                .with_guaranteed(FileSystemCapability::TempDirectory)
                .with_guaranteed(FileSystemCapability::Append)
                .with_guaranteed(FileSystemCapability::RecursiveDelete)
                .with_guaranteed(FileSystemCapability::AtomicRename)
                .with_guaranteed(FileSystemCapability::AtomicReplace)
                .with_guaranteed(FileSystemCapability::AtomicFileCopy)
                .with_guaranteed(FileSystemCapability::DurableFileCopy)
                .with_guaranteed(FileSystemCapability::DurableRename)
                .with_guaranteed(FileSystemCapability::DurableWrite)
                .with_guaranteed(FileSystemCapability::ServerSideCopy);
        }
        if self.provider_id == "async-memory-temp-only-provider" {
            capabilities = capabilities
                .with_guaranteed(FileSystemCapability::TempFile)
                .with_guaranteed(FileSystemCapability::TempDirectory);
        }
        if self.atomic_temp_persist {
            capabilities = capabilities.with_guaranteed(FileSystemCapability::AtomicTempPersist);
        }
        if self.create_directory_capability {
            capabilities = capabilities.with_guaranteed(FileSystemCapability::CreateDirectory);
        }
        if self.extended_capabilities {
            for capability in [
                FileSystemCapability::RangeRead,
                FileSystemCapability::ConditionalRead,
                FileSystemCapability::ChecksumValidation,
                FileSystemCapability::ConditionalWrite,
                FileSystemCapability::EmptyDirectory,
                FileSystemCapability::ConditionalDelete,
                FileSystemCapability::Symlink,
                FileSystemCapability::AtomicTreeCopy,
                FileSystemCapability::DurableTreeCopy,
            ] {
                capabilities = capabilities.with_guaranteed(capability);
            }
        }
        if self.core_capabilities {
            capabilities = capabilities
                .with_guaranteed(FileSystemCapability::Copy)
                .with_guaranteed(FileSystemCapability::Read)
                .with_guaranteed(FileSystemCapability::Write)
                .with_guaranteed(FileSystemCapability::List);
        }
        if self.read_only {
            capabilities = capabilities.with_guaranteed(FileSystemCapability::Read);
        }
        provider_properties(
            FileSystemProperties::new(
                FileSystemInfo::new(
                    FileSystemId::new("async-memory-contract").expect("async provider id must be valid"),
                    self.provider_id,
                    PathSemantics::Hierarchical,
                ),
                capabilities,
                self.limits,
                PathConstraints::absolute(),
                SymlinkPolicy::Reject,
            )
            .expect("async memory properties must be valid"),
        )
    }

    fn stat<'a>(&'a self, request: StatRequest<'a>) -> SpiFuture<'a, FsResult<StatResponse>> {
        let path = request.path().clone();
        let entry = self
            .entries
            .lock()
            .expect("async memory state lock must succeed")
            .get(path.as_str())
            .cloned();
        let fault = self.fault;
        let stat_call = self.stat_calls.fetch_add(1, Ordering::Relaxed) + 1;
        let cleanup_stat_panics = Arc::clone(&self.cleanup_stat_panics);
        Box::pin(async move {
            if cleanup_stat_panics.load(Ordering::Acquire) {
                panic!("async cleanup stat panic");
            }
            if fault == AsyncMemoryFault::CleanupStatError {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Stat,
                    "cleanup stat error",
                ));
            }
            if matches!(fault, AsyncMemoryFault::StatFailsOnCall(call) if call == stat_call) && entry.is_some() {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Stat,
                    "injected indexed metadata observation failure",
                ));
            }
            if fault == AsyncMemoryFault::StatFails && entry.is_some() {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Stat,
                    "injected metadata observation failure",
                ));
            }
            match entry {
                Some(Entry::File(bytes)) => {
                    let mut metadata = FileMetadata::new(if fault == AsyncMemoryFault::ObjectKinds {
                        FileKind::Object
                    } else {
                        FileKind::File
                    });
                    metadata = match fault {
                        AsyncMemoryFault::StatUnknownLength => metadata.with_len(None),
                        AsyncMemoryFault::StatWrongLength => metadata.with_len(Some(bytes.len() as u64 + 1)),
                        _ => metadata.with_len(Some(bytes.len() as u64)),
                    };
                    if fault == AsyncMemoryFault::WrongStatMetadata {
                        metadata = metadata.with_kind(FileKind::Directory).with_len(None);
                    }
                    Ok(StatResponse::new(path, metadata))
                }
                Some(Entry::Directory) => Ok(StatResponse::new(
                    path,
                    FileMetadata::new(if fault == AsyncMemoryFault::ObjectKinds {
                        FileKind::Prefix
                    } else {
                        FileKind::Directory
                    }),
                )),
                Some(Entry::Symlink) => Ok(StatResponse::new(path, FileMetadata::new(FileKind::Symlink))),
                None if fault == AsyncMemoryFault::MissingPathExists => {
                    Ok(StatResponse::new(path, FileMetadata::new(FileKind::File)))
                }
                None if fault == AsyncMemoryFault::CleanupVerifyStatPanic => {
                    panic!("async cleanup verification stat panic")
                }
                None if fault == AsyncMemoryFault::CleanupVerifyStatError => Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Stat,
                    "async cleanup verification stat error",
                )),
                None => Err(FsError::new(
                    FsErrorKind::NotFound,
                    FsOperation::Stat,
                    "async memory entry absent",
                )),
            }
        })
    }

    fn list<'a>(&'a self, request: ListRequest<'a>) -> SpiFuture<'a, FsResult<OpenedAsyncDirectoryStream>> {
        let mut entries = if self.fault == AsyncMemoryFault::ListEscapesNamespace {
            vec![DirEntry::new(
                Path::parse("/outside-list-root").expect("fixed list entry path must be valid"),
                FileKind::Directory,
            )]
        } else if self.fault == AsyncMemoryFault::EmptyList {
            Vec::new()
        } else {
            listed_entries(
                &self.entries.lock().expect("async memory state lock must succeed"),
                request.scope().path().expect("hierarchical fixture scope"),
                request.options().options(),
                self.fault != AsyncMemoryFault::ListDropsMetadata,
                self.fault == AsyncMemoryFault::ListAlwaysRecursive,
                self.fault == AsyncMemoryFault::ListAlwaysDirectChildren,
            )
        };
        for entry in &mut entries {
            let wrong_kind = match self.fault {
                AsyncMemoryFault::ListFileAsDirectory if entry.path.as_str().ends_with("/first") => {
                    Some(FileKind::Directory)
                }
                AsyncMemoryFault::ListDirectoryAsFile if entry.path.as_str().ends_with("/nested") => {
                    Some(FileKind::File)
                }
                AsyncMemoryFault::ListFileAsObject if entry.path.as_str().ends_with("/first") => Some(FileKind::Object),
                _ => None,
            };
            if let Some(kind) = wrong_kind {
                entry.kind = kind.clone();
                if let Some(metadata) = &mut entry.metadata {
                    *metadata = FileMetadata::new(kind);
                }
            }
        }
        Box::pin(async move {
            Ok(OpenedAsyncDirectoryStream::new(Box::new(AsyncMemoryDirectoryStream {
                entries: entries.into_iter(),
            })))
        })
    }

    fn open_reader<'a>(&'a self, request: OpenReaderRequest<'a>) -> SpiFuture<'a, FsResult<OpenedAsyncReader>> {
        let reader_call = self.reader_calls.fetch_add(1, Ordering::Relaxed) + 1;
        self.read_requests
            .lock()
            .expect("async read request lock must succeed")
            .push((
                request.options().options().offset(),
                request.options().options().length(),
            ));
        if reader_call == self.read_error_call.load(Ordering::Acquire) {
            return Box::pin(async {
                Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::OpenReader,
                    "injected indexed reader failure",
                ))
            });
        }
        if self.gate_controls(AsyncCopyCancellationStage::Reader) {
            let gate = Arc::clone(&self.copy_gate);
            return Box::pin(async move { wait_copy_gate(gate, AsyncCopyCancellationStage::Reader).await });
        }
        let path = request.path().clone();
        let info = Self::info(&path);
        let bytes = self
            .entries
            .lock()
            .expect("async memory state lock must succeed")
            .get(path.as_str())
            .cloned();
        let fault = self.fault;
        if fault == AsyncMemoryFault::ReadPanics {
            return Box::pin(async { panic!("injected async reader panic") });
        }
        let versions = Arc::clone(&self.versions);
        let options = request.options().options().clone();
        Box::pin(async move {
            if fault == AsyncMemoryFault::ReadFails {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::OpenReader,
                    "injected reader failure",
                ));
            }
            let Some(Entry::File(mut bytes)) = bytes else {
                return Err(FsError::new(
                    FsErrorKind::NotFound,
                    FsOperation::OpenReader,
                    "async memory entry absent",
                ));
            };
            let current = current_version(&versions, &path);
            if (options
                .if_match()
                .as_ref()
                .is_some_and(|version| version.as_str() != current.as_str())
                && fault != AsyncMemoryFault::IgnoreReadIfMatch)
                || (options
                    .if_none_match()
                    .as_ref()
                    .is_some_and(|version| version.as_str() == current.as_str())
                    && fault != AsyncMemoryFault::IgnoreReadIfNoneMatch)
            {
                return Err(FsError::new(
                    FsErrorKind::PreconditionFailed,
                    FsOperation::OpenReader,
                    "async memory read condition failed",
                ));
            }
            if fault == AsyncMemoryFault::ReadWrongBytes
                || (fault == AsyncMemoryFault::ChecksumIgnoresCorruption
                    && options.checksum() == ChecksumPolicy::Required
                    && path.as_str().contains("checksum-failure"))
            {
                bytes = b"wrong bytes".to_vec();
            }
            if options.checksum() == ChecksumPolicy::Required
                && path.as_str().contains("checksum-failure")
                && fault != AsyncMemoryFault::ChecksumIgnoresCorruption
            {
                return Err(FsError::new(
                    FsErrorKind::DataCorruption,
                    FsOperation::Read,
                    "async memory checksum mismatch",
                ));
            }
            let offset = options.offset().unwrap_or(0);
            let ignore_offset =
                fault == AsyncMemoryFault::IgnoreInteriorReadOffset && offset > 0 && offset < bytes.len() as u64;
            let start = if ignore_offset {
                0
            } else {
                offset.min(bytes.len() as u64) as usize
            };
            let end = options.length().map_or(bytes.len(), |length| {
                start.saturating_add(length as usize).min(bytes.len())
            });
            bytes = bytes[start..end].to_vec();
            Ok(OpenedAsyncReader::new(
                info,
                Box::new(AsyncMemoryReader { bytes, offset: 0 }),
            ))
        })
    }

    fn open_writer<'a>(&'a self, request: OpenWriterRequest<'a>) -> SpiFuture<'a, FsResult<OpenedAsyncWriter>> {
        let selected_stage = self.stage();
        let stage = if self.gate_controls(AsyncCopyCancellationStage::Writer)
            || self.gate_controls(AsyncCopyCancellationStage::Commit)
        {
            selected_stage
        } else {
            AsyncCopyCancellationStage::NativeAttempt
        };
        let path = request.path().clone();
        let info = Self::info(&path);
        let state = Arc::clone(&self.entries);
        let versions = Arc::clone(&self.versions);
        let copy_gate = Arc::clone(&self.copy_gate);
        let write_gate = Arc::clone(&self.write_gate);
        let writer_abort_release = Arc::clone(&self.writer_abort_release);
        let writer_abort_calls = Arc::clone(&self.writer_abort_calls);
        let fault = self.fault;
        let disposition = request.options().options().disposition();
        let atomicity = request.options().options().atomicity();
        let precondition = request.options().options().precondition().clone();
        let durability = request.options().options().durability();
        Box::pin(async move {
            if fault == AsyncMemoryFault::WriteFails {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::OpenWriter,
                    "injected writer failure",
                ));
            }
            std::future::poll_fn(|context| {
                write_gate
                    .lock()
                    .expect("write gate lock")
                    .poll(AsyncWriteCancellationStage::Open, context)
            })
            .await;
            Ok(OpenedAsyncWriter::new(
                info,
                Box::new(AsyncMemoryWriter {
                    stage,
                    state,
                    versions,
                    copy_gate,
                    write_gate,
                    writer_abort_release,
                    writer_abort_calls,
                    path,
                    bytes: Vec::new(),
                    partial_published: false,
                    fault,
                    disposition,
                    atomicity,
                    durability,
                    precondition,
                }),
            ))
        })
    }

    fn create_directory<'a>(
        &'a self,
        request: CreateDirectoryRequest<'a>,
    ) -> SpiFuture<'a, FsResult<CreateDirectoryOutcome>> {
        let path = request.path().clone();
        let recursive = request.options().options().recursive();
        let exists_ok = request.options().options().exists_ok();
        let entries = Arc::clone(&self.entries);
        let fault = self.fault;
        Box::pin(async move {
            let mut entries = entries.lock().expect("async memory state lock must succeed");
            let already_existed = entries.contains_key(path.as_str());
            if already_existed && !exists_ok {
                match fault {
                    AsyncMemoryFault::IgnoreDirectoryExistsOk => {
                        return Ok(CreateDirectoryOutcome::new(true));
                    }
                    AsyncMemoryFault::DirectoryRejectPermissionDenied => {
                        return Err(FsError::new(
                            FsErrorKind::PermissionDenied,
                            FsOperation::CreateDir,
                            "injected incorrect existing-directory rejection",
                        ));
                    }
                    AsyncMemoryFault::DirectoryRejectWrongProvider => {
                        return Err(FsError::new(
                            FsErrorKind::AlreadyExists,
                            FsOperation::CreateDir,
                            "injected existing-directory rejection with wrong provider",
                        )
                        .with_provider("unexpected-provider"));
                    }
                    AsyncMemoryFault::DirectoryRejectRemovesTarget => {
                        entries.remove(path.as_str());
                        return Err(FsError::new(
                            FsErrorKind::AlreadyExists,
                            FsOperation::CreateDir,
                            "injected existing-directory rejection after removal",
                        ));
                    }
                    _ => {
                        return Err(FsError::new(
                            FsErrorKind::AlreadyExists,
                            FsOperation::CreateDir,
                            "async memory directory already exists",
                        ));
                    }
                }
            }
            if fault == AsyncMemoryFault::CreateDirectoryFails {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CreateDir,
                    "injected directory creation failure",
                ));
            }
            if fault == AsyncMemoryFault::CreateDirectoryFailsOnExistsOk && exists_ok {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CreateDir,
                    "injected exists_ok directory creation failure",
                ));
            }
            let mut created_ancestors = 0;
            if recursive && fault != AsyncMemoryFault::RecursiveCreateLeavesParentsMissing {
                for (index, _) in path.as_str().match_indices('/').filter(|(index, _)| *index > 0) {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        entries.entry(path.as_str()[..index].to_owned())
                    {
                        entry.insert(Entry::Directory);
                        created_ancestors += 1;
                    }
                }
            }
            let already_existed = entries.insert(path.as_str().to_owned(), Entry::Directory).is_some();
            let outcome = CreateDirectoryOutcome::new(already_existed);
            Ok(if recursive {
                outcome.with_created_ancestors(created_ancestors)
            } else {
                outcome
            })
        })
    }

    fn delete_file<'a>(&'a self, request: DeleteFileRequest<'a>) -> SpiFuture<'a, FsResult<DeleteOutcome>> {
        let path = request.path().clone();
        let entries = Arc::clone(&self.entries);
        let fault = self.fault;
        let condition = request.options().options().if_match().cloned();
        let versions = Arc::clone(&self.versions);
        Box::pin(async move {
            if fault == AsyncMemoryFault::CleanupDeletePanic {
                panic!("cleanup delete panic");
            }
            if fault == AsyncMemoryFault::CleanupDeleteError {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Delete,
                    "cleanup delete error",
                ));
            }
            if let Some(condition) = condition
                && entries
                    .lock()
                    .expect("async memory state lock")
                    .contains_key(path.as_str())
                && condition != current_version(&versions, &path)
                && fault != AsyncMemoryFault::IgnoreDeleteIfMatch
            {
                return Err(FsError::new(
                    FsErrorKind::PreconditionFailed,
                    FsOperation::Delete,
                    "async memory delete condition failed",
                ));
            }
            let mut entries = entries.lock().expect("async memory state lock must succeed");
            let existed = entries.contains_key(path.as_str());
            let removed = fault != AsyncMemoryFault::DeleteNoOp && entries.remove(path.as_str()).is_some();
            Ok(DeleteOutcome::new(!existed && !removed).with_deleted_entries(u64::from(removed)))
        })
    }

    fn delete_directory<'a>(&'a self, request: DeleteDirectoryRequest<'a>) -> SpiFuture<'a, FsResult<DeleteOutcome>> {
        let path = request.path().clone();
        let entries = Arc::clone(&self.entries);
        let recursive = request.options().options().recursive();
        let fault = self.fault;
        Box::pin(async move {
            if fault == AsyncMemoryFault::CleanupDeletePanic {
                panic!("cleanup delete panic");
            }
            if fault == AsyncMemoryFault::CleanupDeleteError {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::Delete,
                    "cleanup delete error",
                ));
            }
            let missing = if fault == AsyncMemoryFault::RecursiveDeleteReportsMissing {
                let mut entries = entries.lock().expect("async memory state lock must succeed");
                if recursive {
                    let path = path.as_str();
                    entries.retain(|entry_path, _| {
                        entry_path != path
                            && !(entry_path.starts_with(path) && entry_path.as_bytes().get(path.len()) == Some(&b'/'))
                    });
                } else {
                    entries.remove(path.as_str());
                }
                true
            } else if fault == AsyncMemoryFault::DeleteNoOp {
                true
            } else {
                let mut entries = entries.lock().expect("async memory state lock must succeed");
                let removed = entries.remove(path.as_str());
                let mut removed_descendant = false;
                if recursive && fault != AsyncMemoryFault::RecursiveDeleteLeavesChildren {
                    let prefix = format!("{}/", path.as_str().trim_end_matches('/'));
                    let before = entries.len();
                    entries.retain(|entry_path, _| !entry_path.starts_with(&prefix));
                    removed_descendant = entries.len() != before;
                }
                removed.is_none() && !removed_descendant
            };
            Ok(DeleteOutcome::new(missing))
        })
    }

    fn try_copy<'a>(&'a self, request: CopyRequest<'a>) -> SpiFuture<'a, Result<CopyAttempt, SpiCopyFailure>> {
        if self.gate_controls(AsyncCopyCancellationStage::NativeAttempt) {
            if self.fault == AsyncMemoryFault::CopyCancelFailsBeforeStage {
                return Box::pin(async {
                    Err(SpiCopyFailure::new(
                        FsError::new(
                            FsErrorKind::PermissionDenied,
                            FsOperation::Copy,
                            "injected copy failure before cancellation stage",
                        ),
                        CopyFailureState::Unchanged,
                        CopyStats::default(),
                    ))
                });
            }
            let gate = Arc::clone(&self.copy_gate);
            return Box::pin(async move { wait_copy_gate(gate, AsyncCopyCancellationStage::NativeAttempt).await });
        }
        let options = request.options().options();
        let mode = options.mode();
        let atomicity = options.atomicity();
        let durable = options.durability() == DurabilityRequirement::Required;
        let server_side = options.server_side() == ServerSidePreference::Require;
        let conflict = options.conflict();
        let fallback_only = self.provider_id == "async-memory-fallback-provider";
        if self.native_copy
            || (!fallback_only
                && (durable
                    || server_side
                    || options.mode() == CopyMode::Tree
                    || conflict == CopyConflictPolicy::Overwrite))
        {
            let source = request.source().clone();
            let target = request.target().clone();
            let entries = Arc::clone(&self.entries);
            let fault = self.fault;
            return Box::pin(async move {
                if fault == AsyncMemoryFault::ServerSideCopyFails && server_side {
                    return Err(SpiCopyFailure::new(
                        FsError::new(
                            FsErrorKind::PermissionDenied,
                            FsOperation::Copy,
                            "injected async server-side copy failure",
                        ),
                        CopyFailureState::Unchanged,
                        CopyStats::default(),
                    ));
                }
                let mut entries = entries.lock().expect("async memory state lock must succeed");
                let Some(entry) = entries.get(source.as_str()).cloned() else {
                    return Err(SpiCopyFailure::new(
                        FsError::new(
                            FsErrorKind::NotFound,
                            FsOperation::Copy,
                            "async memory copy source absent",
                        ),
                        CopyFailureState::Unchanged,
                        CopyStats::default(),
                    ));
                };
                if entries.contains_key(target.as_str()) {
                    match conflict {
                        CopyConflictPolicy::Fail => {
                            return Err(SpiCopyFailure::new(
                                FsError::new(
                                    FsErrorKind::AlreadyExists,
                                    FsOperation::Copy,
                                    "async memory copy target already exists",
                                ),
                                CopyFailureState::Unchanged,
                                CopyStats::default(),
                            ));
                        }
                        CopyConflictPolicy::Skip => {
                            return Ok(CopyAttempt::Completed(CopyOutcome::new(
                                CopyStats {
                                    skipped: 1,
                                    ..CopyStats::default()
                                },
                                CopyMethod::Native,
                                AchievedAtomicity::NonAtomic,
                            )));
                        }
                        CopyConflictPolicy::Overwrite => {}
                    }
                }
                let mut stats = match &entry {
                    Entry::File(bytes) => CopyStats {
                        files: 1,
                        bytes: bytes.len() as u64,
                        ..CopyStats::default()
                    },
                    Entry::Directory => CopyStats {
                        directories: 1,
                        ..CopyStats::default()
                    },
                    Entry::Symlink => CopyStats {
                        symlinks: 1,
                        ..CopyStats::default()
                    },
                };
                let directory = matches!(&entry, Entry::Directory);
                let overwritten = entries.contains_key(target.as_str()) && conflict == CopyConflictPolicy::Overwrite;
                stats.overwritten = u64::from(overwritten);
                if !(overwritten && fault == AsyncMemoryFault::CopyOverwriteKeepsTarget) {
                    entries.insert(target.as_str().to_owned(), entry);
                }
                if directory && fault != AsyncMemoryFault::DirectoryCopyDropsChildren {
                    let source_prefix = format!("{}/", source.as_str().trim_end_matches('/'));
                    let target_prefix = format!("{}/", target.as_str().trim_end_matches('/'));
                    let descendants = entries
                        .iter()
                        .filter_map(|(path, entry)| {
                            path.strip_prefix(&source_prefix)
                                .map(|relative| (format!("{target_prefix}{relative}"), entry.clone()))
                        })
                        .collect::<Vec<_>>();
                    for (path, entry) in descendants {
                        match &entry {
                            Entry::File(bytes) => {
                                stats.files += 1;
                                stats.bytes += bytes.len() as u64;
                            }
                            Entry::Directory => stats.directories += 1,
                            Entry::Symlink => stats.symlinks += 1,
                        }
                        entries.insert(path, entry);
                    }
                }
                if mode == CopyMode::Tree && fault == AsyncMemoryFault::TreeCopyWrongStats {
                    stats.bytes = 0;
                }
                if mode == CopyMode::Tree {
                    match fault {
                        AsyncMemoryFault::TreeCopyFileObjectCountsOverflow => {
                            stats.files = u64::MAX;
                            stats.objects = 2;
                        }
                        AsyncMemoryFault::TreeCopyDirectoryPrefixCountsOverflow => {
                            stats.directories = u64::MAX;
                            stats.prefixes = 3;
                        }
                        AsyncMemoryFault::TreeCopyExtraSymlinkCount => stats.symlinks = 1,
                        _ => {}
                    }
                }
                Ok(CopyAttempt::Completed(
                    CopyOutcome::new(
                        stats,
                        if server_side && fault != AsyncMemoryFault::ServerSideCopyFallsBack {
                            CopyMethod::ServerSide
                        } else {
                            CopyMethod::Native
                        },
                        if atomicity == AtomicityRequirement::Required
                            && !(mode == CopyMode::File && fault == AsyncMemoryFault::AtomicFileCopyNonAtomic)
                            && !(mode == CopyMode::Tree && fault == AsyncMemoryFault::AtomicTreeCopyNonAtomic)
                        {
                            AchievedAtomicity::Atomic
                        } else {
                            AchievedAtomicity::NonAtomic
                        },
                    )
                    .with_durable(
                        durable
                            && !(mode == CopyMode::File && fault == AsyncMemoryFault::DurableFileCopyNonDurable)
                            && !(mode == CopyMode::Tree && fault == AsyncMemoryFault::DurableTreeCopyNonDurable),
                    ),
                ))
            });
        }
        Box::pin(async { Ok(CopyAttempt::Declined(CopyDeclineReason::NotApplicable)) })
    }

    fn rename<'a>(&'a self, request: RenameRequest<'a>) -> SpiFuture<'a, Result<RenameOutcome, SpiRenameFailure>> {
        self.rename_calls.fetch_add(1, Ordering::Relaxed);
        let source = request.source().clone();
        let target = request.target().clone();
        let entries = Arc::clone(&self.entries);
        let fault = self.fault;
        let atomicity = request.options().options().atomicity();
        let durability = request.options().options().durability();
        let overwrite = request.options().options().overwrite();
        Box::pin(async move {
            let mut entries = entries.lock().expect("async memory state lock must succeed");
            if !overwrite && entries.contains_key(target.as_str()) {
                return Err(SpiRenameFailure::new(
                    FsError::new(
                        FsErrorKind::AlreadyExists,
                        FsOperation::Rename,
                        "async memory rename target already exists",
                    ),
                    RenameFailureState::Unchanged,
                ));
            }
            if fault != AsyncMemoryFault::RenameNoOp {
                let Some(entry) = entries.remove(source.as_str()) else {
                    return Err(SpiRenameFailure::new(
                        FsError::new(FsErrorKind::NotFound, FsOperation::Rename, "async memory entry absent"),
                        RenameFailureState::Unchanged,
                    ));
                };
                entries.insert(target.as_str().to_owned(), entry);
            }
            drop(entries);
            let (reported_source, reported_target) = if fault == AsyncMemoryFault::RenameWrongOutcome {
                (
                    Path::parse("/contract/async-wrong-rename-source").expect("generated path must be valid"),
                    Path::parse("/contract/async-wrong-rename-target").expect("generated path must be valid"),
                )
            } else {
                (source, target)
            };
            Ok(RenameOutcome::new(
                reported_source,
                reported_target,
                if atomicity == AtomicityRequirement::Required && fault != AsyncMemoryFault::AtomicRenameNonAtomic {
                    AchievedAtomicity::Atomic
                } else {
                    AchievedAtomicity::NonAtomic
                },
                PublicationMethod::Direct,
            )
            .with_durable(
                durability == DurabilityRequirement::Required && fault != AsyncMemoryFault::DurableRenameNonDurable,
            ))
        })
    }

    fn create_temp_file<'a>(&'a self, request: CreateTempFileRequest) -> SpiFuture<'a, FsResult<OpenedAsyncTempFile>> {
        let entries = Arc::clone(&self.entries);
        let calls = Arc::clone(&self.temp_creation_calls);
        let error_call = Arc::clone(&self.temp_creation_error_call);
        let fault = self.fault;
        let options = request.options().clone();
        Box::pin(async move {
            let call = calls.fetch_add(1, Ordering::Relaxed) + 1;
            if fault == AsyncMemoryFault::TempCreationFails || call == error_call.load(Ordering::Acquire) {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CreateTemp,
                    "injected temporary creation failure",
                ));
            }
            let path = allocate_async_temp(
                &entries,
                false,
                options.parent(),
                options.prefix(),
                options.suffix(),
                fault,
            );
            Ok(OpenedAsyncTempFile::new(
                Self::info(&path).with_metadata(FileMetadata::new(FileKind::File)),
                Box::new(AsyncTempSession {
                    entries,
                    path,
                    fault,
                    cleanup_calls: Arc::clone(&self.temp_cleanup_calls),
                    cleanup_error_call: Arc::clone(&self.temp_cleanup_error_call),
                }),
            ))
        })
    }

    fn create_temp_directory<'a>(
        &'a self,
        request: CreateTempDirectoryRequest,
    ) -> SpiFuture<'a, FsResult<OpenedAsyncTempDirectory>> {
        let entries = Arc::clone(&self.entries);
        let calls = Arc::clone(&self.temp_creation_calls);
        let error_call = Arc::clone(&self.temp_creation_error_call);
        let fault = self.fault;
        let options = request.options().clone();
        Box::pin(async move {
            let call = calls.fetch_add(1, Ordering::Relaxed) + 1;
            if fault == AsyncMemoryFault::TempCreationFails || call == error_call.load(Ordering::Acquire) {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CreateTemp,
                    "injected temporary creation failure",
                ));
            }
            let path = allocate_async_temp(
                &entries,
                true,
                options.parent(),
                options.prefix(),
                options.suffix(),
                fault,
            );
            Ok(OpenedAsyncTempDirectory::new(
                Self::info(&path).with_metadata(FileMetadata::new(FileKind::Directory)),
                Box::new(AsyncTempSession {
                    entries,
                    path,
                    fault,
                    cleanup_calls: Arc::clone(&self.temp_cleanup_calls),
                    cleanup_error_call: Arc::clone(&self.temp_cleanup_error_call),
                }),
            ))
        })
    }
}

#[cfg(feature = "async")]
struct AsyncMemoryDirectoryStream {
    entries: std::vec::IntoIter<DirEntry>,
}

#[cfg(feature = "async")]
impl AsyncDirectoryStreamSession for AsyncMemoryDirectoryStream {
    fn next_entry_async<'a>(&'a mut self) -> SpiFuture<'a, FsResult<Option<DirEntry>>> {
        Box::pin(async move { Ok(self.entries.next()) })
    }
}

#[cfg(feature = "async")]
struct AsyncMemoryReader {
    bytes: Vec<u8>,
    offset: usize,
}

#[cfg(feature = "async")]
impl AsyncInput for AsyncMemoryReader {
    type Item = u8;

    unsafe fn poll_read_unchecked(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        output: &mut [u8],
        index: usize,
        count: usize,
    ) -> Poll<IoResult<usize>> {
        let this = self.get_mut();
        if count == 0 || this.offset == this.bytes.len() {
            Poll::Ready(Ok(0))
        } else {
            let length = count.min(this.bytes.len() - this.offset);
            output[index..index + length].copy_from_slice(&this.bytes[this.offset..this.offset + length]);
            this.offset += length;
            Poll::Ready(Ok(length))
        }
    }
}

#[cfg(feature = "async")]
struct AsyncMemoryWriter {
    stage: AsyncCopyCancellationStage,
    copy_gate: Arc<Mutex<CopyGate>>,
    write_gate: Arc<Mutex<WriteGate>>,
    writer_abort_release: Arc<AtomicBool>,
    writer_abort_calls: Arc<AtomicUsize>,
    state: Arc<Mutex<HashMap<String, Entry>>>,
    versions: Arc<Mutex<HashMap<String, u64>>>,
    path: Path,
    bytes: Vec<u8>,
    partial_published: bool,
    fault: AsyncMemoryFault,
    disposition: WriteDisposition,
    atomicity: AtomicityRequirement,
    durability: DurabilityRequirement,
    precondition: WritePrecondition,
}

#[cfg(feature = "async")]
impl AsyncOutput for AsyncMemoryWriter {
    type Item = u8;

    unsafe fn poll_write_unchecked(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        input: &[u8],
        index: usize,
        count: usize,
    ) -> Poll<IoResult<usize>> {
        let this = self.get_mut();
        if this.fault == AsyncMemoryFault::CopyWriteFails {
            return Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "copy write failed",
            )));
        }
        if this.fault == AsyncMemoryFault::WriteAbortPublishesPartial && !this.partial_published && count > 0 {
            let accepted = (count / 2).max(1);
            let prefix = &input[index..index + accepted];
            this.bytes.extend_from_slice(prefix);
            this.state
                .lock()
                .expect("async memory state lock must succeed")
                .insert(this.path.as_str().to_owned(), Entry::File(this.bytes.clone()));
            bump_version(&this.versions, &this.path);
            this.write_gate.lock().expect("write gate lock").accepted += accepted as u64;
            this.partial_published = true;
            return Poll::Ready(Ok(accepted));
        }
        if this
            .write_gate
            .lock()
            .expect("write gate lock")
            .poll(AsyncWriteCancellationStage::Write, context)
            .is_pending()
        {
            return Poll::Pending;
        }
        if this.stage == AsyncCopyCancellationStage::Writer {
            match this
                .copy_gate
                .lock()
                .expect("async copy gate lock must succeed")
                .poll_stage(AsyncCopyCancellationStage::Writer, context)
            {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(()) => {}
            }
        }
        {
            this.bytes.extend_from_slice(&input[index..index + count]);
            this.write_gate.lock().expect("write gate lock").accepted += count as u64;
            Poll::Ready(Ok(count))
        }
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<IoResult<()>> {
        self.write_gate
            .lock()
            .expect("write gate lock")
            .poll(AsyncWriteCancellationStage::Flush, context)
            .map(Ok)
    }
}

#[cfg(feature = "async")]
impl AsyncFileWriteSession for AsyncMemoryWriter {
    fn commit_async<'a>(self: Pin<&'a mut Self>) -> SpiFuture<'a, Result<WriteOutcome, WriteFailure>> {
        if self.as_ref().get_ref().stage == AsyncCopyCancellationStage::Commit {
            let gate = Arc::clone(&self.as_ref().get_ref().copy_gate);
            return Box::pin(async move { wait_copy_gate(gate, AsyncCopyCancellationStage::Commit).await });
        }
        let this = self.get_mut();
        let state = Arc::clone(&this.state);
        let versions = Arc::clone(&this.versions);
        let path = this.path.clone();
        let bytes = this.bytes.clone();
        let fault = this.fault;
        let disposition = this.disposition;
        let atomicity = this.atomicity;
        let durability = this.durability;
        let precondition = this.precondition.clone();
        let bytes_written = bytes.len() as u64;
        let write_gate = Arc::clone(&this.write_gate);
        Box::pin(async move {
            std::future::poll_fn(|context| {
                write_gate
                    .lock()
                    .expect("write gate lock")
                    .poll(AsyncWriteCancellationStage::Commit, context)
            })
            .await;
            let destination_exists = state
                .lock()
                .expect("async memory state lock must succeed")
                .contains_key(path.as_str());
            if (fault == AsyncMemoryFault::BasicCommitFails && path.as_str().ends_with("write-create"))
                || (fault == AsyncMemoryFault::OwningCommitFails && path.as_str().ends_with("owning-write"))
                || (fault == AsyncMemoryFault::ReplaceCommitFails && path.as_str().ends_with("write-replace"))
            {
                return Err(WriteFailure::new(
                    FsError::new(
                        FsErrorKind::PermissionDenied,
                        FsOperation::CommitWriter,
                        "basic commit failed",
                    ),
                    WriteFailureState::RetryableNotPublished,
                ));
            }
            if disposition == WriteDisposition::CreateNew
                && destination_exists
                && fault != AsyncMemoryFault::CreateNewOverwrites
            {
                return Err(WriteFailure::new(
                    FsError::new(
                        FsErrorKind::AlreadyExists,
                        FsOperation::CommitWriter,
                        "async memory destination already exists",
                    ),
                    WriteFailureState::NotPublished,
                ));
            }
            if precondition == WritePrecondition::IfAbsent && destination_exists {
                return Err(WriteFailure::new(
                    FsError::new(
                        FsErrorKind::PreconditionFailed,
                        FsOperation::CommitWriter,
                        "async memory destination violates if-absent",
                    ),
                    WriteFailureState::NotPublished,
                ));
            }
            let current_version = current_version(&versions, &path);
            if let WritePrecondition::IfMatch(version) = &precondition
                && (version.as_str() != current_version.as_str() || !destination_exists)
                && fault != AsyncMemoryFault::IgnoreWriteIfMatch
            {
                return Err(WriteFailure::new(
                    FsError::new(
                        FsErrorKind::PreconditionFailed,
                        FsOperation::CommitWriter,
                        "async memory destination violates if-match",
                    ),
                    WriteFailureState::NotPublished,
                ));
            }
            if fault != AsyncMemoryFault::WriteDropsBytes
                && !(fault == AsyncMemoryFault::DurableWriteDropsBytes && durability == DurabilityRequirement::Required)
                && !(fault == AsyncMemoryFault::AtomicReplaceKeepsOldBytes
                    && atomicity == AtomicityRequirement::Required
                    && destination_exists)
                && !(fault == AsyncMemoryFault::CopyDropsTarget
                    && path.as_str().contains("copy-basic-")
                    && path.as_str().ends_with("copy-target"))
            {
                let mut state = state.lock().expect("async memory state lock must succeed");
                let bytes = if disposition == WriteDisposition::CreateOrReplace
                    && fault == AsyncMemoryFault::ReplaceKeepsSuffix
                {
                    let mut combined = bytes.clone();
                    if let Some(Entry::File(existing)) = state.get(path.as_str()) {
                        combined.extend_from_slice(existing.get(bytes.len()..).unwrap_or_default());
                    }
                    combined
                } else if disposition == WriteDisposition::Append && fault != AsyncMemoryFault::AppendOverwrites {
                    let mut combined = match state.get(path.as_str()) {
                        Some(Entry::File(existing)) => existing.clone(),
                        Some(Entry::Directory | Entry::Symlink) | None => Vec::new(),
                    };
                    combined.extend_from_slice(&bytes);
                    combined
                } else {
                    bytes
                };
                state.insert(path.as_str().to_owned(), Entry::File(bytes));
                drop(state);
                bump_version(&versions, &path);
            }
            Ok(WriteOutcome::new(
                if atomicity == AtomicityRequirement::Required && fault != AsyncMemoryFault::AtomicReplaceNonAtomic {
                    AchievedAtomicity::Atomic
                } else {
                    AchievedAtomicity::NonAtomic
                },
                PublicationMethod::Direct,
            )
            .with_bytes_written(bytes_written)
            .with_durable(
                durability == DurabilityRequirement::Required && fault != AsyncMemoryFault::DurableWriteDropsBytes,
            ))
        })
    }

    fn abort_async<'a>(self: Pin<&'a mut Self>) -> SpiFuture<'a, FsResult<WriteAbortOutcome>> {
        let this = self.get_mut();
        Box::pin(async move {
            this.writer_abort_calls.fetch_add(1, Ordering::AcqRel);
            if !this.writer_abort_release.load(Ordering::Acquire) {
                future::poll_fn(|_| Poll::<()>::Pending).await;
            }
            if this.path.as_str().contains("copy-conflict-target")
                && this.fault == AsyncMemoryFault::CopyConflictAbortPublishesAsUnchanged
            {
                this.state
                    .lock()
                    .expect("async memory state lock")
                    .insert(this.path.as_str().to_owned(), Entry::File(this.bytes.clone()));
                return Ok(WriteAbortOutcome::NotPublished);
            }
            if this.fault == AsyncMemoryFault::RecoveryAbortFailsOnce
                && (this.copy_gate.lock().expect("copy gate lock").ever_reached
                    || !this.write_gate.lock().expect("write gate lock").observed.is_empty())
            {
                this.fault = AsyncMemoryFault::None;
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::AbortWriter,
                    "recovery abort failed once",
                ));
            }
            if this.path.as_str().contains("write-aborted") {
                if this.fault == AsyncMemoryFault::AbortFailsOnce {
                    this.fault = AsyncMemoryFault::None;
                    return Err(FsError::new(
                        FsErrorKind::PermissionDenied,
                        FsOperation::AbortWriter,
                        "abort failed once",
                    ));
                }
                if this.fault == AsyncMemoryFault::AbortLies {
                    this.state
                        .lock()
                        .expect("async memory state lock")
                        .insert(this.path.as_str().to_owned(), Entry::File(this.bytes.clone()));
                }
            }
            if this.path.as_str().contains("write-conditional")
                && this.fault == AsyncMemoryFault::ConditionalAbortReportsPublished
            {
                this.state
                    .lock()
                    .expect("async memory state lock")
                    .insert(this.path.as_str().to_owned(), Entry::File(this.bytes.clone()));
                return Ok(WriteAbortOutcome::Published);
            }
            if (this.fault == AsyncMemoryFault::CopyAbortPublishes
                && this.copy_gate.lock().expect("copy gate lock").ever_reached)
                || (this.fault == AsyncMemoryFault::WriteAbortPublishes
                    && !this.write_gate.lock().expect("write gate lock").observed.is_empty())
            {
                this.state
                    .lock()
                    .expect("async memory state lock")
                    .insert(this.path.as_str().to_owned(), Entry::File(this.bytes.clone()));
            }
            if this.fault == AsyncMemoryFault::WriteAbortPublishesPartial {
                return Ok(WriteAbortOutcome::Published);
            }
            Ok(WriteAbortOutcome::NotPublished)
        })
    }

    fn cancel_on_drop(self: Pin<&mut Self>) {
        let _ = self;
    }
}

/// Derives a fixture-local publication target from the temporary source path.
///
/// Keeping the source suffix makes independent temporary resources publish to
/// distinct paths without relying on a global mutable counter.
fn keep_target(source: &Path) -> Path {
    Path::parse(&format!("/kept{}", source.as_str())).expect("generated keep target must be valid")
}

/// Allocates an isolated path and inserts its temporary resource entry.
///
/// `entries` owns the fixture namespace and `directory` selects the resource
/// kind. The returned path is already present in that namespace.
#[cfg(feature = "async")]
fn allocate_async_temp(
    entries: &Arc<Mutex<HashMap<String, Entry>>>,
    directory: bool,
    parent: Option<&Path>,
    prefix: &str,
    suffix: &str,
    fault: AsyncMemoryFault,
) -> Path {
    let mut entries = entries.lock().expect("async memory state lock must succeed");
    let parent = if fault == AsyncMemoryFault::TempIgnoresOptions {
        "/contract"
    } else {
        parent.map_or("/contract", Path::as_str)
    };
    let (prefix, suffix) = if fault == AsyncMemoryFault::TempIgnoresOptions {
        (".async-tmp-", "")
    } else if fault == AsyncMemoryFault::TempWrongPrefixBasename {
        (
            if directory {
                "xcontract-directory-"
            } else {
                "xcontract-file-"
            },
            suffix,
        )
    } else if fault == AsyncMemoryFault::TempPrefixOnlyInParent {
        ("unrelated-", suffix)
    } else {
        (prefix, suffix)
    };
    let parent = if fault == AsyncMemoryFault::TempPrefixOnlyInParent {
        format!(
            "{parent}/{}parent",
            if directory {
                "contract-directory-"
            } else {
                "contract-file-"
            },
        )
    } else {
        parent.to_owned()
    };
    let separator = if parent == "/" { "" } else { "/" };
    let mut sequence = entries.len();
    let path = loop {
        let candidate = Path::parse(&format!("{parent}{separator}{prefix}{sequence}{suffix}"))
            .expect("generated temporary path must be valid");
        if fault == AsyncMemoryFault::TempReusesLivePath || !entries.contains_key(candidate.as_str()) {
            break candidate;
        }
        sequence = sequence.checked_add(1).expect("temporary sequence exhausted");
    };
    entries.insert(
        path.as_str().to_owned(),
        if directory {
            Entry::Directory
        } else {
            Entry::File(Vec::new())
        },
    );
    path
}

/// Minimal asynchronous temporary-resource session for suite self-tests.
///
/// The session mutates the shared fixture namespace and applies its configured
/// fault when cleanup is requested.
#[cfg(feature = "async")]
struct AsyncTempSession {
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    path: Path,
    fault: AsyncMemoryFault,
    cleanup_calls: Arc<AtomicUsize>,
    cleanup_error_call: Arc<AtomicUsize>,
}

#[cfg(feature = "async")]
fn publish_temp_resource(
    entries: &mut HashMap<String, Entry>,
    source: &Path,
    target: &Path,
    fault: AsyncMemoryFault,
    keeping: bool,
) {
    let source_prefix = format!("{}/", source.as_str());
    let target_prefix = format!("{}/", target.as_str());
    let root = entries.remove(source.as_str()).expect("temporary entry must exist");
    let descendants: Vec<(String, Entry)> = entries
        .iter()
        .filter(|(path, _)| path.starts_with(&source_prefix))
        .map(|(path, entry)| (path.clone(), entry.clone()))
        .collect();
    entries.retain(|path, _| !path.starts_with(&source_prefix));
    entries.retain(|path, _| path != target.as_str() && !path.starts_with(&target_prefix));

    let drop_file = matches!(
        (keeping, fault),
        (true, AsyncMemoryFault::TempKeepDropsFileContents) | (false, AsyncMemoryFault::TempPersistDropsFileContents)
    );
    let drop_children = match (keeping, fault) {
        (true, AsyncMemoryFault::TempKeepDropsDirectoryChildren) => true,
        (false, AsyncMemoryFault::TempPersistDropsDirectoryChildren) => true,
        (false, AsyncMemoryFault::TempOverwriteDropsDirectoryChildren) => {
            target.as_str().contains("temp-overwritten-directory")
        }
        _ => false,
    };
    let root = if drop_file {
        match root {
            Entry::File(_) => Entry::File(Vec::new()),
            other => other,
        }
    } else {
        root
    };
    entries.insert(target.as_str().to_owned(), root);
    if !drop_children {
        for (old_path, entry) in descendants {
            let suffix = old_path
                .strip_prefix(&source_prefix)
                .expect("descendant path must have temporary source prefix");
            entries.insert(format!("{target_prefix}{suffix}"), entry);
        }
    }
}

#[cfg(feature = "async")]
impl AsyncTempResourceSpi for AsyncTempSession {
    fn cleanup<'a>(self: Pin<&'a mut Self>) -> SpiFuture<'a, FsResult<()>> {
        let this = self.get_mut();
        let entries = Arc::clone(&this.entries);
        let path = this.path.clone();
        let fault = this.fault;
        let calls = Arc::clone(&this.cleanup_calls);
        let error_call = Arc::clone(&this.cleanup_error_call);
        Box::pin(async move {
            let call = calls.fetch_add(1, Ordering::Relaxed) + 1;
            if call == error_call.load(Ordering::Acquire) {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CleanupTemp,
                    "injected indexed temp cleanup failure",
                ));
            }
            if fault == AsyncMemoryFault::TempCleanupFailsOnce {
                return Err(FsError::new(
                    FsErrorKind::PermissionDenied,
                    FsOperation::CleanupTemp,
                    "injected temp cleanup failure",
                ));
            }
            if fault != AsyncMemoryFault::TempCleanupNoOp {
                let mut entries = entries.lock().expect("async memory state lock must succeed");
                let path = path.as_str();
                entries.retain(|candidate, _| {
                    candidate != path
                        && !(candidate.starts_with(path) && candidate.as_bytes().get(path.len()) == Some(&b'/'))
                });
            }
            Ok(())
        })
    }

    fn keep<'a>(self: Pin<&'a mut Self>) -> SpiFuture<'a, Result<PersistOutcome, SpiPersistFailure>> {
        let this = self.get_mut();
        let entries = Arc::clone(&this.entries);
        let source = this.path.clone();
        let fault = this.fault;
        Box::pin(async move {
            if fault == AsyncMemoryFault::TempKeepFails {
                return Err(SpiPersistFailure::new(
                    FsError::new(FsErrorKind::Io, FsOperation::KeepTemp, "injected temp keep failure"),
                    PersistFailureState::NotPublished,
                ));
            }
            let target = keep_target(&source);
            let mut entries = entries.lock().expect("async memory state lock must succeed");
            publish_temp_resource(&mut entries, &source, &target, fault, true);
            Ok(PersistOutcome::new(
                target,
                AchievedAtomicity::Atomic,
                PublicationMethod::Direct,
            ))
        })
    }

    fn persist<'a>(
        self: Pin<&'a mut Self>,
        request: PersistRequest<'a>,
    ) -> SpiFuture<'a, Result<PersistOutcome, SpiPersistFailure>> {
        let this = self.get_mut();
        let entries = Arc::clone(&this.entries);
        let source = this.path.clone();
        let target = request.target().clone();
        let atomicity = request.options().atomicity();
        let fault = this.fault;
        Box::pin(async move {
            if fault == AsyncMemoryFault::TempNativeDirectoryOverwrite && request.options().overwrite() {
                let entries = entries.lock().expect("async memory state lock must succeed");
                let target_prefix = format!("{}/", target.as_str());
                if entries.keys().any(|path| path.starts_with(&target_prefix)) {
                    return Err(SpiPersistFailure::new(
                        FsError::new(
                            FsErrorKind::Conflict,
                            FsOperation::PersistTemp,
                            "native directory overwrite rejects a non-empty target",
                        ),
                        PersistFailureState::NotPublished,
                    ));
                }
            }
            if fault == AsyncMemoryFault::TempPersistFails {
                return Err(SpiPersistFailure::new(
                    FsError::new(
                        FsErrorKind::Io,
                        FsOperation::PersistTemp,
                        "injected temp persist failure",
                    ),
                    PersistFailureState::NotPublished,
                ));
            }
            let mut entries = entries.lock().expect("async memory state lock must succeed");
            publish_temp_resource(&mut entries, &source, &target, fault, false);
            let reported_target = if fault == AsyncMemoryFault::TempPersistWrongTarget {
                Path::parse("/contract/async-wrong-persist-target").expect("generated path must be valid")
            } else {
                target
            };
            Ok(PersistOutcome::new(
                reported_target,
                if atomicity == AtomicityRequirement::Required && fault != AsyncMemoryFault::AtomicTempPersistNonAtomic
                {
                    AchievedAtomicity::Atomic
                } else {
                    AchievedAtomicity::NonAtomic
                },
                PublicationMethod::Direct,
            ))
        })
    }
}
