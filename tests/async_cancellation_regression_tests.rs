// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

#![cfg(feature = "async")]

use std::error::Error;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

pub use ::qubit_fs_testkit;
use qubit_fs::copy::AsyncCopyOperationState;
use qubit_fs::copy::CopyFailureState;
use qubit_fs::metadata::FileSystemLimit;
use qubit_fs::metadata::FileSystemLimits;
use qubit_fs::write::AsyncFileWriter;
use qubit_fs::write::AsyncWriteAllOperationState;
use qubit_fs::write::AsyncWriterRecovery;
use qubit_fs::write::WriteAbortOutcome;
use qubit_fs::write::WriteFailureState;
use qubit_fs::write::WriterState;
use qubit_fs_testkit as testkit;
use qubit_fs_testkit::AsyncFileSystemContractSuite;
use qubit_fs_testkit::AsyncFileSystemFixture;
use qubit_fs_testkit::AsyncWriteCancellationStage;
use qubit_fs_testkit::ContractCheckId;
use qubit_fs_testkit::ContractCheckOutcome;
use qubit_fs_testkit::ContractSource;
use qubit_fs_testkit::ContractWriterFailure;
use qubit_fs_testkit::FileSystemContract;
use qubit_fs_testkit::FixtureSupport;

use self::common::AsyncMemoryFixture;
use self::common::async_memory_file_system::run_controlled;

mod common;

/// Dropping copy execution at the commit gate transfers its operation once.
#[test]
fn test_copy_execution_drop_retains_operation_recovery() {
    let fixture = AsyncMemoryFixture::new();
    fixture.delay_next_copy_cancellation_acknowledgement();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut check = Box::pin(suite.run_check(ContractCheckId::AsyncCopyCancelCommit));
    let mut context = Context::from_waker(Waker::noop());
    let mut reached_commit = false;
    for _ in 0..64 {
        assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
        if fixture.copy_cancellation_stage_reached() {
            reached_commit = true;
            break;
        }
    }
    assert!(reached_commit, "copy writer must be held at the provider commit gate");
    assert_eq!(fixture.writer_abort_calls(), 0, "recovery abort must not have started");
    drop(check);

    assert!(
        !fixture.copy_cancellation_is_armed(),
        "copy commit gate must be released"
    );
    assert_eq!(fixture.copy_cancellation_disarm_calls(), 1, "copy gate releases once");
    assert_eq!(
        fixture.writer_abort_calls(),
        0,
        "dropping execution must not start abort"
    );
    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("interrupted copy execution must retain recovery evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::AsyncCopyCancelCommit));
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained copy operation source");
    let retained = source.take().expect("copy operation transfers exactly once");
    assert!(
        source.take().is_none(),
        "copy recovery responsibility cannot transfer twice"
    );
    let mut retained = retained
        .downcast::<ContractWriterFailure<qubit_fs::copy::AsyncCopyOperation>>()
        .unwrap_or_else(|_| panic!("expected retained copy operation"));
    assert_eq!(
        retained.writer().state(),
        AsyncCopyOperationState::Failed(CopyFailureState::Indeterminate)
    );
    let recovery = retained.writer_mut().take_recovery().expect("copy writer recovery");
    let mut writer = match recovery {
        AsyncWriterRecovery::Opened(writer) => *writer,
        AsyncWriterRecovery::Rejected(_) => panic!("commit gate must retain an opened copy writer"),
    };
    assert_eq!(
        run_controlled(writer.abort_async()).expect("explicit copy abort"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(writer.state(), WriterState::Aborted);
    assert_eq!(
        retained.writer().state(),
        AsyncCopyOperationState::Failed(CopyFailureState::Indeterminate),
        "explicit abort preserves the operation's cancellation facts",
    );
    run_controlled(fixture.teardown()).expect("copy probe cleanup");
    assert!(fixture.is_empty(), "copy probe resources must be cleaned");
}

/// Dropping write execution at the commit gate transfers its operation once.
#[test]
fn test_write_execution_drop_retains_operation_recovery() {
    let fixture = AsyncMemoryFixture::new();
    fixture.delay_next_write_cancellation_acknowledgement();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut check = Box::pin(suite.run_check(ContractCheckId::WriteCancelCommit));
    let mut context = Context::from_waker(Waker::noop());
    let mut reached_commit = false;
    for _ in 0..64 {
        assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
        if fixture.write_cancellation_stage_reached() {
            reached_commit = true;
            break;
        }
    }
    assert!(reached_commit, "write writer must be held at the provider commit gate");
    assert_eq!(fixture.writer_abort_calls(), 0, "recovery abort must not have started");
    drop(check);

    assert!(
        !fixture.write_cancellation_is_armed(),
        "write commit gate must be released"
    );
    assert_eq!(fixture.write_cancellation_disarm_calls(), 1, "write gate releases once");
    assert_eq!(
        fixture.writer_abort_calls(),
        0,
        "dropping execution must not start abort"
    );
    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("interrupted write execution must retain recovery evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::WriteCancelCommit));
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained write operation source");
    let retained = source.take().expect("write operation transfers exactly once");
    assert!(
        source.take().is_none(),
        "write recovery responsibility cannot transfer twice"
    );
    let mut retained = retained
        .downcast::<ContractWriterFailure<qubit_fs::write::AsyncWriteAllOperation>>()
        .unwrap_or_else(|_| panic!("expected retained write operation"));
    assert_eq!(
        retained.writer().state(),
        AsyncWriteAllOperationState::Failed(WriteFailureState::Indeterminate)
    );
    let recovery = retained.writer_mut().take_recovery().expect("write writer recovery");
    let mut writer = match recovery {
        AsyncWriterRecovery::Opened(writer) => *writer,
        AsyncWriterRecovery::Rejected(_) => panic!("commit gate must retain an opened write writer"),
    };
    assert_eq!(
        run_controlled(writer.abort_async()).expect("explicit write abort"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(writer.state(), WriterState::Aborted);
    assert_eq!(
        retained.writer().state(),
        AsyncWriteAllOperationState::Failed(WriteFailureState::Indeterminate),
        "explicit abort preserves the operation's cancellation facts",
    );
    run_controlled(fixture.teardown()).expect("write probe cleanup");
    assert!(fixture.is_empty(), "write probe resources must be cleaned");
}

/// Dropping copy cancellation while recovery abort is suspended retains the
/// writer.
#[test]
fn test_copy_cancellation_abort_drop_retains_writer_for_retry() {
    let fixture = AsyncMemoryFixture::new();
    fixture.suspend_writer_abort();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut check = Box::pin(suite.run_check(ContractCheckId::AsyncCopyCancelCommit));
    let mut context = Context::from_waker(Waker::noop());
    let mut reached_abort = false;
    for _ in 0..64 {
        assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
        if fixture.writer_abort_calls() > 0 {
            reached_abort = true;
            break;
        }
    }
    assert!(reached_abort, "copy cancellation must suspend in provider abort");
    drop(check);

    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("interrupted copy recovery must retain cleanup evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::AsyncCopyCancelCommit));
    assert!(failure.message().contains("copy cancellation recovery was interrupted"));
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained copy recovery source");
    let retained = source.take().expect("copy writer transfers exactly once");
    let mut retained = retained
        .downcast::<ContractWriterFailure<AsyncFileWriter>>()
        .unwrap_or_else(|_| panic!("expected retained copy recovery writer"));

    fixture.release_writer_abort();
    assert_eq!(
        run_controlled(retained.writer_mut().abort_async()).expect("copy abort retry"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(retained.writer().state(), WriterState::Aborted);
    run_controlled(fixture.teardown()).expect("copy probe cleanup");
    assert!(fixture.is_empty(), "copy probe resources must be cleaned");
}

/// Dropping write cancellation while recovery abort is suspended retains the
/// writer.
#[test]
fn test_write_cancellation_abort_drop_retains_writer_for_retry() {
    let fixture = AsyncMemoryFixture::new();
    fixture.suspend_writer_abort();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut check = Box::pin(suite.run_check(ContractCheckId::WriteCancelCommit));
    let mut context = Context::from_waker(Waker::noop());
    let mut reached_abort = false;
    for _ in 0..64 {
        assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
        if fixture.writer_abort_calls() > 0 {
            reached_abort = true;
            break;
        }
    }
    assert!(reached_abort, "write cancellation must suspend in provider abort");
    drop(check);

    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("interrupted write recovery must retain cleanup evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::WriteCancelCommit));
    assert!(
        failure
            .message()
            .contains("write cancellation recovery was interrupted")
    );
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained write recovery source");
    let retained = source.take().expect("write writer transfers exactly once");
    let mut retained = retained
        .downcast::<ContractWriterFailure<AsyncFileWriter>>()
        .unwrap_or_else(|_| panic!("expected retained write recovery writer"));

    fixture.release_writer_abort();
    assert_eq!(
        run_controlled(retained.writer_mut().abort_async()).expect("write abort retry"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(retained.writer().state(), WriterState::Aborted);
    run_controlled(fixture.teardown()).expect("write probe cleanup");
    assert!(fixture.is_empty(), "write probe resources must be cleaned");
}

/// Unwinding during a suspended copy recovery abort retains its writer.
#[test]
fn test_copy_cancellation_abort_unwind_retains_writer_for_retry() {
    let fixture = AsyncMemoryFixture::new();
    fixture.suspend_writer_abort();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let unwind = catch_unwind(AssertUnwindSafe(|| {
        let mut check = std::pin::pin!(suite.run_check(ContractCheckId::AsyncCopyCancelCommit));
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..64 {
            assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
            if fixture.writer_abort_calls() > 0 {
                panic!("injected unwind while copy abort is suspended");
            }
        }
        panic!("copy abort was never suspended");
    }));
    assert!(unwind.is_err());

    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("unwound copy recovery must retain cleanup evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::AsyncCopyCancelCommit));
    assert!(failure.message().contains("copy cancellation recovery was interrupted"));
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained copy recovery source");
    let retained = source.take().expect("copy writer transfers exactly once");
    let mut retained = retained
        .downcast::<ContractWriterFailure<AsyncFileWriter>>()
        .unwrap_or_else(|_| panic!("expected retained copy recovery writer"));

    fixture.release_writer_abort();
    assert_eq!(
        run_controlled(retained.writer_mut().abort_async()).expect("copy abort retry"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(retained.writer().state(), WriterState::Aborted);
    run_controlled(fixture.teardown()).expect("copy probe cleanup");
    assert!(fixture.is_empty(), "copy probe resources must be cleaned");
}

/// Unwinding during a suspended write recovery abort retains its writer.
#[test]
fn test_write_cancellation_abort_unwind_retains_writer_for_retry() {
    let fixture = AsyncMemoryFixture::new();
    fixture.suspend_writer_abort();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let unwind = catch_unwind(AssertUnwindSafe(|| {
        let mut check = std::pin::pin!(suite.run_check(ContractCheckId::WriteCancelCommit));
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..64 {
            assert!(matches!(check.as_mut().poll(&mut context), Poll::Pending));
            if fixture.writer_abort_calls() > 0 {
                panic!("injected unwind while write abort is suspended");
            }
        }
        panic!("write abort was never suspended");
    }));
    assert!(unwind.is_err());

    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("unwound write recovery must retain cleanup evidence");
    assert_eq!(failure.check(), Some(ContractCheckId::WriteCancelCommit));
    assert!(
        failure
            .message()
            .contains("write cancellation recovery was interrupted")
    );
    let source = Error::source(failure)
        .and_then(|source| source.downcast_ref::<ContractSource>())
        .expect("retained write recovery source");
    let retained = source.take().expect("write writer transfers exactly once");
    let mut retained = retained
        .downcast::<ContractWriterFailure<AsyncFileWriter>>()
        .unwrap_or_else(|_| panic!("expected retained write recovery writer"));

    fixture.release_writer_abort();
    assert_eq!(
        run_controlled(retained.writer_mut().abort_async()).expect("write abort retry"),
        WriteAbortOutcome::NotPublished,
    );
    assert_eq!(retained.writer().state(), WriterState::Aborted);
    run_controlled(fixture.teardown()).expect("write probe cleanup");
    assert!(fixture.is_empty(), "write probe resources must be cleaned");
}

/// Every stage is acknowledged after multiple real provider suspensions.
#[test]
fn test_async_copy_cancellation_waits_for_each_stage() {
    let fixture = AsyncMemoryFixture::new();
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(FileSystemContract::Copy).await;
        run.assert_satisfied_with(&[
            ContractCheckId::AsyncCopyCancelNativeAttempt,
            ContractCheckId::AsyncCopyCancelReader,
            ContractCheckId::AsyncCopyCancelWriter,
            ContractCheckId::AsyncCopyCancelCommit,
        ]);
    });
    assert!(fixture.is_empty(), "cancellation probes must be cleaned");
}

/// Dropping an in-flight assertion does not start asynchronous cleanup.
#[test]
fn test_async_copy_cancellation_drop_leaves_explicit_teardown_responsibility() {
    let fixture = AsyncMemoryFixture::new();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut assertion = Box::pin(suite.run_contract(FileSystemContract::Copy));
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    assert!(matches!(assertion.as_mut().poll(&mut context), Poll::Pending));
    drop(assertion);

    run_controlled(fixture.teardown()).expect("explicit fixture teardown must succeed");
    assert!(fixture.is_empty(), "explicit fixture teardown must reclaim data");
}

/// Four stage gates report independently counted accepted bytes.
#[test]
fn test_async_write_cancellation_verifies_every_stage() {
    let fixture = AsyncMemoryFixture::new();
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        suite.run_contract(FileSystemContract::Write).await.assert_satisfied();
    });
    assert!(fixture.is_empty(), "write cancellation must release all resources");
    assert_eq!(
        fixture.write_cancellation_stages(),
        [
            testkit::AsyncWriteCancellationStage::Open,
            testkit::AsyncWriteCancellationStage::Write,
            testkit::AsyncWriteCancellationStage::Flush,
            testkit::AsyncWriteCancellationStage::Commit,
        ]
    );
}

/// Callers can require a normally optional probe without weakening cleanup
/// checks.
#[test]
fn test_run_can_require_optional_cancellation_evidence() {
    let fixture = AsyncMemoryFixture::without_cancellation_cases();
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(testkit::FileSystemContract::Copy).await;
        run.assert_satisfied();
        assert!(run.requirements_satisfied());
        assert!(!run.all_applicable_checks_verified());
        assert!(!run.requirements_satisfied_with(&[
            testkit::ContractCheckId::AsyncCopyCancelNativeAttempt,
            testkit::ContractCheckId::AsyncCopyCancelReader,
            testkit::ContractCheckId::AsyncCopyCancelWriter,
            testkit::ContractCheckId::AsyncCopyCancelCommit,
        ]));
    });
}

/// A single missing copy stage stays optional by default and fails strict
/// requirements.
#[test]
fn test_single_unavailable_copy_cancellation_stage_is_independent() {
    let cancellation_checks = [
        (
            ContractCheckId::AsyncCopyCancelNativeAttempt,
            testkit::AsyncCopyCancellationStage::NativeAttempt,
        ),
        (
            ContractCheckId::AsyncCopyCancelReader,
            testkit::AsyncCopyCancellationStage::Reader,
        ),
        (
            ContractCheckId::AsyncCopyCancelWriter,
            testkit::AsyncCopyCancellationStage::Writer,
        ),
        (
            ContractCheckId::AsyncCopyCancelCommit,
            testkit::AsyncCopyCancellationStage::Commit,
        ),
    ];
    let required = cancellation_checks.map(|(id, _)| id);

    for (_, missing_stage) in cancellation_checks {
        let fixture = AsyncMemoryFixture::without_copy_cancellation_stage(missing_stage);
        run_controlled(async {
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            let run = suite.run_contract(FileSystemContract::Copy).await;
            for (id, stage) in cancellation_checks {
                let check = run
                    .report()
                    .checks()
                    .iter()
                    .find(|check| check.id() == id)
                    .expect("copy cancellation check must be recorded");
                if stage == missing_stage {
                    assert!(matches!(
                        check.outcome(),
                        ContractCheckOutcome::SkippedOptional { reason } if !reason.is_empty()
                    ));
                } else {
                    assert!(matches!(check.outcome(), ContractCheckOutcome::Passed));
                }
            }
            run.assert_satisfied();
            assert!(!run.requirements_satisfied_with(&required));
        });
        assert!(fixture.is_empty(), "independent copy stage probes must be cleaned");
    }
}

/// Missing write cancellation instrumentation is optional by default but can
/// be required explicitly for each stage.
#[test]
fn test_unavailable_write_cancellation_stages_are_optional() {
    let fixture = AsyncMemoryFixture::without_cancellation_cases();
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(FileSystemContract::Write).await;
        for id in [
            testkit::ContractCheckId::WriteCancelOpen,
            testkit::ContractCheckId::WriteCancelWrite,
            testkit::ContractCheckId::WriteCancelFlush,
            testkit::ContractCheckId::WriteCancelCommit,
        ] {
            let check = run
                .report()
                .checks()
                .iter()
                .find(|check| check.id() == id)
                .expect("write cancellation check must be recorded");
            assert!(matches!(
                check.outcome(),
                ContractCheckOutcome::SkippedOptional { reason } if !reason.is_empty()
            ));
        }
        assert!(run.requirements_satisfied());
        assert!(!run.all_applicable_checks_verified());
        assert!(!run.requirements_satisfied_with(&[
            testkit::ContractCheckId::WriteCancelOpen,
            testkit::ContractCheckId::WriteCancelWrite,
            testkit::ContractCheckId::WriteCancelFlush,
            testkit::ContractCheckId::WriteCancelCommit,
        ]));
    });
}

/// One missing stage does not suppress the other three write probes.
#[test]
fn test_single_unavailable_write_cancellation_stage_is_independent() {
    for missing in [
        testkit::AsyncWriteCancellationStage::Open,
        testkit::AsyncWriteCancellationStage::Write,
        testkit::AsyncWriteCancellationStage::Flush,
        testkit::AsyncWriteCancellationStage::Commit,
    ] {
        let fixture = AsyncMemoryFixture::without_write_cancellation_stage(missing);
        run_controlled(async {
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            let run = suite.run_contract(FileSystemContract::Write).await;
            for (id, stage) in [
                (
                    testkit::ContractCheckId::WriteCancelOpen,
                    testkit::AsyncWriteCancellationStage::Open,
                ),
                (
                    testkit::ContractCheckId::WriteCancelWrite,
                    testkit::AsyncWriteCancellationStage::Write,
                ),
                (
                    testkit::ContractCheckId::WriteCancelFlush,
                    testkit::AsyncWriteCancellationStage::Flush,
                ),
                (
                    testkit::ContractCheckId::WriteCancelCommit,
                    testkit::AsyncWriteCancellationStage::Commit,
                ),
            ] {
                let check = run
                    .report()
                    .checks()
                    .iter()
                    .find(|check| check.id() == id)
                    .expect("stage check");
                if stage == missing {
                    assert!(matches!(check.outcome(), ContractCheckOutcome::SkippedOptional { .. }));
                } else {
                    assert!(matches!(check.outcome(), ContractCheckOutcome::Passed));
                }
            }
            assert!(run.requirements_satisfied());
            assert!(!run.requirements_satisfied_with(&[match missing {
                testkit::AsyncWriteCancellationStage::Open => {
                    testkit::ContractCheckId::WriteCancelOpen
                }
                testkit::AsyncWriteCancellationStage::Write => {
                    testkit::ContractCheckId::WriteCancelWrite
                }
                testkit::AsyncWriteCancellationStage::Flush => {
                    testkit::ContractCheckId::WriteCancelFlush
                }
                testkit::AsyncWriteCancellationStage::Commit => {
                    testkit::ContractCheckId::WriteCancelCommit
                }
            }]));
        });
        assert!(fixture.is_empty(), "independent stage probes must be cleaned");
    }
}

/// A false NotPublished abort must be rejected using independent target
/// evidence.
#[test]
fn test_write_cancellation_rejects_abort_that_publishes() {
    let fixture =
        AsyncMemoryFixture::with_fault(self::common::async_memory_file_system::AsyncMemoryFault::WriteAbortPublishes);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_controlled(async {
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            suite.run_contract(FileSystemContract::Write).await.assert_satisfied();
        });
    }));
    run_controlled(fixture.teardown()).expect("explicit cleanup after faulty abort");
    assert!(result.is_err(), "cancellation accepted a false NotPublished claim");
}

/// Preparing a probe must not request a payload that the facade must reject.
#[test]
fn test_write_cancellation_probe_respects_declared_write_limits() {
    for maximum in [1, 4] {
        let fixture = AsyncMemoryFixture::with_cancellation_limits(
            FileSystemLimits::unknown().with_max_write_bytes(FileSystemLimit::Maximum(maximum)),
        );
        for stage in [
            AsyncWriteCancellationStage::Open,
            AsyncWriteCancellationStage::Write,
            AsyncWriteCancellationStage::Flush,
            AsyncWriteCancellationStage::Commit,
        ] {
            let prepared = run_controlled(fixture.prepare_write_cancellation(stage, "bounded-probe"))
                .expect("preparation must succeed");
            match prepared {
                FixtureSupport::Supported(probe) => {
                    assert!(
                        probe.case().bytes().len() as u64 <= maximum,
                        "probe payload exceeds the provider limit"
                    );
                    probe.disarm().expect("prepared probe must disarm");
                }
                FixtureSupport::Unsupported => panic!("positive limits permit every write stage"),
            }
        }
        run_controlled(fixture.teardown()).expect("bounded fixture teardown");
    }
}

/// Cancellation while observing initial state must release the prepared gate.
#[test]
fn test_write_cancellation_disarms_during_initial_observation() {
    let fixture = AsyncMemoryFixture::new();
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut assertion = Box::pin(suite.run_contract(FileSystemContract::Write));
    let mut context = Context::from_waker(Waker::noop());
    assert!(assertion.as_mut().poll(&mut context).is_pending());
    assert!(fixture.write_cancellation_is_armed());
    assert!(fixture.write_cancellation_stages().is_empty());
    drop(assertion);
    assert!(
        !fixture.write_cancellation_is_armed(),
        "observation cancellation leaked the gate"
    );
    run_controlled(fixture.teardown()).expect("explicit observation cleanup");
}

/// A panic while reading a cancellation case retains the disarm obligation.
#[test]
fn test_cancellation_case_panics_disarm_once_and_retain_cleanup_failure() {
    for contract in [FileSystemContract::Copy, FileSystemContract::Write] {
        for (fault, expected_disarm_error) in [
            (
                self::common::async_memory_file_system::AsyncMemoryFault::CancellationCasePanics,
                false,
            ),
            (
                self::common::async_memory_file_system::AsyncMemoryFault::CancellationCasePanicsAndDisarmFails,
                true,
            ),
        ] {
            let fixture = AsyncMemoryFixture::with_fault(fault);
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            let check_id = match contract {
                FileSystemContract::Copy => ContractCheckId::AsyncCopyCancelNativeAttempt,
                FileSystemContract::Write => ContractCheckId::WriteCancelOpen,
                _ => unreachable!(),
            };
            run_controlled(suite.run_check(check_id));
            let panic = suite
                .run()
                .failures()
                .iter()
                .find_map(|failure| failure.take_panic_payload())
                .expect("case panic payload must be retained");
            assert_eq!(
                panic.downcast_ref::<&str>(),
                Some(&match contract {
                    FileSystemContract::Copy => "injected copy cancellation case panic",
                    FileSystemContract::Write => "injected write cancellation case panic",
                    _ => unreachable!(),
                })
            );
            let cleanup_failures = suite.run().cleanup().failures();
            assert_eq!(cleanup_failures.len(), usize::from(expected_disarm_error));
            if expected_disarm_error {
                let original =
                    std::error::Error::source(&cleanup_failures[0]).expect("cleanup retains the original disarm cause");
                let expected_cause = match contract {
                    FileSystemContract::Copy => "injected copy probe disarm failure",
                    FileSystemContract::Write => "injected write probe disarm failure",
                    _ => unreachable!(),
                };
                assert!(original.to_string().contains(expected_cause));
            }

            match contract {
                FileSystemContract::Copy => {
                    assert!(!fixture.copy_cancellation_is_armed());
                    assert_eq!(fixture.copy_cancellation_disarm_calls(), 1);
                    assert_eq!(fixture.copy_acknowledgement_polls(), 0);
                    assert!(!fixture.copy_cancellation_stage_reached());
                }
                FileSystemContract::Write => {
                    assert!(!fixture.write_cancellation_is_armed());
                    assert_eq!(fixture.write_cancellation_disarm_calls(), 1);
                    assert_eq!(fixture.write_acknowledgement_polls(), 0);
                    assert!(!fixture.write_cancellation_stage_reached());
                }
                _ => unreachable!(),
            }
        }
    }
}

/// Missing copy capability makes cancellation inapplicable, not unverified.
#[test]
fn test_unavailable_copy_does_not_require_cancellation_probes() {
    let fixture = AsyncMemoryFixture::without_core_capabilities();
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(testkit::FileSystemContract::Copy).await;
        assert!(run.all_applicable_checks_verified());
    });
}

/// An executed optional probe failure invalidates the entire run.
#[test]
fn test_failed_optional_write_probe_invalidates_run() {
    let fixture =
        AsyncMemoryFixture::with_fault(self::common::async_memory_file_system::AsyncMemoryFault::WriteAbortPublishes);
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(FileSystemContract::Write).await;
        assert!(!run.requirements_satisfied());
        assert_eq!(run.failures()[0].check(), Some(ContractCheckId::WriteCancelWrite));
        let failed = run
            .report()
            .checks()
            .iter()
            .find(|check| check.id() == ContractCheckId::WriteCancelWrite)
            .expect("registered optional probe");
        assert!(matches!(failed.outcome(), ContractCheckOutcome::Failed { .. }));
        assert!(
            run.report()
                .checks()
                .iter()
                .any(|check| check.id() == ContractCheckId::WriteCancelFlush
                    && matches!(check.outcome(), ContractCheckOutcome::NotRun { .. }))
        );
        assert!(fixture.is_empty(), "failure must still invoke independent teardown");
    });
}

/// Copy cancellation must verify an abort's claim against the actual target.
#[test]
fn test_failed_optional_copy_probe_invalidates_run() {
    let fixture =
        AsyncMemoryFixture::with_fault(self::common::async_memory_file_system::AsyncMemoryFault::CopyAbortPublishes);
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_contract(FileSystemContract::Copy).await;
        assert!(!run.requirements_satisfied(), "copy probe accepted false NotPublished");
        assert_eq!(run.failures()[0].check(), Some(ContractCheckId::AsyncCopyCancelWriter));
        assert!(
            run.report()
                .checks()
                .iter()
                .any(|check| check.id() == ContractCheckId::AsyncCopyCancelWriter
                    && matches!(check.outcome(), ContractCheckOutcome::Failed { .. }))
        );
        assert!(fixture.is_empty(), "failed copy must still teardown");
    });
}

/// A directly published partial write is valid Published cancellation evidence.
#[test]
fn test_partial_published_write_cancellation_is_observable() {
    let fixture = AsyncMemoryFixture::with_fault(
        self::common::async_memory_file_system::AsyncMemoryFault::WriteAbortPublishesPartial,
    );
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::WriteCancelWrite).await;
        run.assert_satisfied_with(&[ContractCheckId::WriteCancelWrite]);
    });
    assert!(fixture.is_empty(), "partial write cancellation must teardown");
}

/// A never-acknowledging write probe remains pending after its stage is
/// reached.
#[test]
fn test_write_cancel_open_can_be_cancelled_while_acknowledgement_is_pending() {
    let fixture = AsyncMemoryFixture::with_fault(
        self::common::async_memory_file_system::AsyncMemoryFault::WriteCancelNeverAcknowledges,
    );
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut execution = Box::pin(suite.run_check(ContractCheckId::WriteCancelOpen));
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    for _ in 0..64 {
        assert!(execution.as_mut().poll(&mut context).is_pending());
        if fixture.write_cancellation_stage_reached() && fixture.write_acknowledgement_polls() > 0 {
            break;
        }
    }
    assert!(
        fixture.write_cancellation_stage_reached(),
        "provider stage was not reached"
    );
    assert!(fixture.write_acknowledgement_polls() > 0, "probe was not polled");
    assert!(execution.as_mut().poll(&mut context).is_pending());
    assert!(execution.as_mut().poll(&mut context).is_pending());
    drop(execution);
    assert!(suite.run().was_interrupted());
    assert!(!suite.run().requirements_satisfied());
    assert!(!matches!(
        suite
            .run()
            .report()
            .checks()
            .iter()
            .find(|check| check.id() == ContractCheckId::WriteCancelOpen)
            .expect("registered write cancellation check")
            .outcome(),
        ContractCheckOutcome::Passed
    ));
    run_controlled(suite.finish());
    assert!(!fixture.write_cancellation_is_armed());
    assert!(fixture.is_empty());
    assert!(!suite.run().requirements_satisfied());
}

/// A never-acknowledging copy probe remains pending after its native stage.
#[test]
fn test_copy_cancel_native_attempt_can_be_cancelled_while_acknowledgement_is_pending() {
    let fixture = AsyncMemoryFixture::with_fault(
        self::common::async_memory_file_system::AsyncMemoryFault::CopyCancelNeverAcknowledges,
    );
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let mut execution = Box::pin(suite.run_check(ContractCheckId::AsyncCopyCancelNativeAttempt));
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    for _ in 0..64 {
        assert!(execution.as_mut().poll(&mut context).is_pending());
        if fixture.copy_cancellation_stage_reached() && fixture.copy_acknowledgement_polls() > 0 {
            break;
        }
    }
    assert!(
        fixture.copy_cancellation_stage_reached(),
        "provider stage was not reached"
    );
    assert!(fixture.copy_acknowledgement_polls() > 0, "probe was not polled");
    assert!(execution.as_mut().poll(&mut context).is_pending());
    assert!(execution.as_mut().poll(&mut context).is_pending());
    drop(execution);
    assert!(suite.run().was_interrupted());
    assert!(!suite.run().requirements_satisfied());
    assert!(!matches!(
        suite
            .run()
            .report()
            .checks()
            .iter()
            .find(|check| check.id() == ContractCheckId::AsyncCopyCancelNativeAttempt)
            .expect("registered copy cancellation check")
            .outcome(),
        ContractCheckOutcome::Passed
    ));
    run_controlled(suite.finish());
    assert!(!fixture.copy_cancellation_is_armed());
    assert!(fixture.is_empty());
    assert!(!suite.run().requirements_satisfied());
}

/// A directly published partial copy target is valid Published cancellation
/// evidence.
#[test]
fn test_partial_published_copy_cancellation_is_observable() {
    let fixture = AsyncMemoryFixture::with_fault(
        self::common::async_memory_file_system::AsyncMemoryFault::WriteAbortPublishesPartial,
    );
    run_controlled(async {
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::AsyncCopyCancelWriter).await;
        run.assert_satisfied_with(&[ContractCheckId::AsyncCopyCancelWriter]);
    });
    assert!(fixture.is_empty(), "partial copy cancellation must teardown");
}
