// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
#![cfg(feature = "async")]

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

pub use ::qubit_fs_testkit;

mod common;

use qubit_fs::AsyncFileSystem;
use qubit_fs::metadata::FileSystemLimit;
use qubit_fs::metadata::FileSystemLimits;
use qubit_fs::path::Path;
use qubit_fs_testkit::AsyncFileSystemContractSuite;
use qubit_fs_testkit::AsyncFileSystemFixture;
use qubit_fs_testkit::ContractCheckId;
use qubit_fs_testkit::ContractCheckOutcome;
use qubit_fs_testkit::FileSystemContract;
use qubit_fs_testkit::FixtureError;
use qubit_fs_testkit::FixtureFuture;
use qubit_fs_testkit::FixtureResult;

use self::common::AsyncMemoryFixture;
use self::common::async_memory_file_system::run_controlled;

struct TeardownFixture {
    inner: AsyncMemoryFixture,
    panic: bool,
    panic_before_future: bool,
    calls: Arc<AtomicUsize>,
}

impl AsyncFileSystemFixture for TeardownFixture {
    fn file_system(&self) -> &AsyncFileSystem {
        self.inner.file_system()
    }

    fn path(&self, relative: &str) -> FixtureResult<Path> {
        self.inner.path(relative)
    }

    fn teardown(&self) -> FixtureFuture<'_, ()> {
        if self.panic_before_future && self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("injected async fixture teardown construction panic");
        }
        if self.panic_before_future {
            return Box::pin(async { Ok(()) });
        }
        Box::pin(async move {
            if self.panic {
                panic!("injected async fixture teardown panic");
            }
            Err(FixtureError::new("injected async fixture teardown failure"))
        })
    }
}

#[test]
fn test_async_finish_capture_retains_teardown_error_and_panic() {
    for (panic, panic_before_future) in [(false, false), (true, false), (false, true)] {
        let fixture = TeardownFixture {
            inner: AsyncMemoryFixture::new(),
            panic,
            panic_before_future,
            calls: Arc::new(AtomicUsize::new(0)),
        };
        run_controlled(async {
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            let run = suite.run_contract(FileSystemContract::ErrorContext).await;
            let failure = run.cleanup().failures().first().expect("teardown failure retained");
            if panic || panic_before_future {
                let payload = failure.take_panic_payload().expect("original teardown panic retained");
                let message = if panic_before_future {
                    "injected async fixture teardown construction panic"
                } else {
                    "injected async fixture teardown panic"
                };
                assert_eq!(payload.downcast_ref::<&str>(), Some(&message));
            }
            assert!(!run.requirements_satisfied());
        });
    }
}

#[test]
fn test_async_explicit_finish_retains_construction_panic_and_can_retry() {
    let fixture = TeardownFixture {
        inner: AsyncMemoryFixture::new(),
        panic: false,
        panic_before_future: true,
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let mut suite = AsyncFileSystemContractSuite::new(&fixture);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_controlled(suite.finish())));
    assert!(
        result.is_err(),
        "explicit finish must preserve its public panic behavior"
    );
    let failure = suite
        .run()
        .cleanup()
        .failures()
        .first()
        .expect("explicit cleanup report retains teardown panic");
    let payload = failure.take_panic_payload().expect("original panic payload retained");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"injected async fixture teardown construction panic")
    );
    assert!(!suite.run().cleanup().completed());

    run_controlled(suite.finish());
    assert!(suite.run().cleanup().completed(), "a later finish retries cleanup");
    assert_eq!(suite.run().cleanup().attempts(), 2);
}

#[test]
fn test_async_suite_records_capability_limits_and_fixture_boundaries() {
    use self::common::AsyncMemoryFixture;
    use self::common::async_memory_file_system::run_controlled;

    run_controlled(async {
        let fixture = AsyncMemoryFixture::without_optional_capabilities();
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::AppendBasic).await;
        run.assert_satisfied();
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::RejectedAsExpected
        ));

        let fixture = AsyncMemoryFixture::tree_copy_without_directory_creation();
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::DirectoryCreate).await;
        run.assert_satisfied();
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::RejectedAsExpected
        ));

        let fixture = AsyncMemoryFixture::with_limits(
            FileSystemLimits::unknown().with_max_path_text_bytes(FileSystemLimit::Maximum(4)),
        );
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::PropertiesLimitPathAdmission).await;
        run.assert_satisfied();
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::RejectedAsExpected
        ));

        let fixture = AsyncMemoryFixture::with_limits(
            FileSystemLimits::unknown().with_max_component_text_bytes(FileSystemLimit::Maximum(4)),
        );
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite
            .run_check(ContractCheckId::PropertiesLimitComponentAdmission)
            .await;
        run.assert_satisfied();
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::RejectedAsExpected
        ));

        let fixture = AsyncMemoryFixture::with_unavailable_seed_calls(None, Some(1));
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::StatFileKind).await;
        assert!(run.failures().is_empty());
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::Unverified { .. }
        ));

        let fixture = AsyncMemoryFixture::with_unavailable_seed_calls(Some(1), None);
        let mut suite = AsyncFileSystemContractSuite::new(&fixture);
        let run = suite.run_check(ContractCheckId::RepresentationEmpty).await;
        assert!(run.failures().is_empty());
        assert!(matches!(
            run.report().checks()[0].outcome(),
            ContractCheckOutcome::Unverified { .. }
        ));
    });
}

#[test]
fn test_async_contract_provider_errors_are_attributed_and_cleaned() {
    use qubit_fs::metadata::FileSystemLimit;
    use qubit_fs::metadata::FileSystemLimits;
    use qubit_fs_testkit::AsyncFileSystemContractSuite;
    use qubit_fs_testkit::ContractCheckId;

    use self::common::AsyncMemoryFault;
    use self::common::AsyncMemoryFixture;
    use self::common::async_memory_file_system::run_controlled;
    use self::common::shared_model::FixtureHook;

    for (fixture, id) in [
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::WriteFails),
            ContractCheckId::WriteAbort,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::WriteFails),
            ContractCheckId::AppendBasic,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::WriteFails),
            ContractCheckId::WriteIfAbsent,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::WriteFails),
            ContractCheckId::WriteIfMatch,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::StatFails),
            ContractCheckId::StatFileKind,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::StatFails),
            ContractCheckId::RepresentationEmpty,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::StatFails),
            ContractCheckId::DirectoryCreate,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::StatFailsOnCall(3)),
            ContractCheckId::DirectoryCreate,
        ),
        (
            AsyncMemoryFixture::with_fault_and_limits(
                AsyncMemoryFault::ReadFails,
                FileSystemLimits::unknown().with_max_read_range_bytes(FileSystemLimit::Maximum(4)),
            ),
            ContractCheckId::ReadRangeLimit,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::CopyWriteFails),
            ContractCheckId::CopyFallbackOverwriteRejected,
        ),
        (
            AsyncMemoryFixture::without_core_capabilities_with_path_error(1),
            ContractCheckId::WriteBasic,
        ),
        (
            AsyncMemoryFixture::without_core_capabilities_with_path_error(1),
            ContractCheckId::CopyBasic,
        ),
        (
            AsyncMemoryFixture::without_core_capabilities_with_path_error(2),
            ContractCheckId::CopyBasic,
        ),
        (
            AsyncMemoryFixture::with_cancellation_path_error_call(1),
            ContractCheckId::AsyncCopyCancelReader,
        ),
        (
            AsyncMemoryFixture::with_path_error_call(1),
            ContractCheckId::WriteOwningOperation,
        ),
        (
            AsyncMemoryFixture::with_fault(AsyncMemoryFault::WriteCancelObserveFails),
            ContractCheckId::WriteCancelCommit,
        ),
        (
            AsyncMemoryFixture::with_path_error_call_and_limits(
                1,
                FileSystemLimits::unknown().with_max_write_bytes(FileSystemLimit::Maximum(4)),
            ),
            ContractCheckId::WriteLimit,
        ),
        (
            AsyncMemoryFixture::with_fault_and_limits(
                AsyncMemoryFault::WriteFails,
                FileSystemLimits::unknown().with_max_write_bytes(FileSystemLimit::Maximum(4)),
            ),
            ContractCheckId::WriteLimit,
        ),
        (
            AsyncMemoryFixture::with_fixture_hook_error_and_limits(
                FixtureHook::ReadFile,
                1,
                FileSystemLimits::unknown().with_max_write_bytes(FileSystemLimit::Maximum(4)),
            ),
            ContractCheckId::WriteLimit,
        ),
    ] {
        run_controlled(async {
            let mut suite = AsyncFileSystemContractSuite::new(&fixture);
            let run = suite.run_check(id).await;
            assert!(
                !run.requirements_satisfied(),
                "{id} must report the injected provider/fixture error: {:?}",
                run.report().checks()
            );
            assert!(run.failures().iter().any(|failure| failure.check() == Some(id)), "{id}");
            suite.finish().await;
        });
        assert!(fixture.is_empty(), "{id}: fixture leaked resources");
    }

    let fixture = AsyncMemoryFixture::with_all_capabilities();
    run_controlled(async {
        let suite = AsyncFileSystemContractSuite::new(&fixture);
        assert!(suite.path("path-contract").as_str().ends_with("path-contract"));
    });
}
