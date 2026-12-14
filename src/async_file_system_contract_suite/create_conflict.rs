// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Creation conflict evidence independent of successful basic writes.

use qubit_fs::error::FsErrorKind;
use qubit_fs::error::FsOperation;
use qubit_fs::metadata::FileSystemCapability;
use qubit_fs::write::WriteDisposition;

use crate::AsyncFileSystemContractSuite;
use crate::ContractCheckId;
use crate::ContractCheckOutcome;
use crate::ContractFailure;
use crate::FixturePreparation;
use crate::FixtureSupport;
use crate::internal::verify_condition;

impl AsyncFileSystemContractSuite<'_> {
    /// Checks that create-new writes reject an existing target and records the
    /// evidence.
    ///
    /// # Returns
    ///
    /// Returns `Ok(())` after recording the check outcome, including when the
    /// check is not applicable or cannot be verified.
    ///
    /// # Panics
    ///
    /// Panics if the check catalog has no preparation scenario for this check.
    ///
    /// # Errors
    ///
    /// Returns a [`ContractFailure`] if the check cannot be executed or the
    /// observed contract outcome is invalid.
    pub(super) async fn check_create_conflict(&mut self) -> Result<(), ContractFailure> {
        let id = ContractCheckId::WriteCreateConflict;
        let outcome = self.execute_create_conflict().await.map_err(|failure| failure.at(id))?;
        self.context
            .record_check(id, Some(FileSystemCapability::Write), outcome);
        Ok(())
    }

    /// Runs the create-new conflict contract against an independently seeded
    /// target.
    ///
    /// The check requires the write to be rejected as already existing and the
    /// target's original bytes to remain unchanged.
    ///
    /// # Returns
    ///
    /// Returns `RejectedAsExpected` when the conflict is verified, or an
    /// unverified or not-applicable outcome when fixture support or write
    /// capability is unavailable.
    ///
    /// # Panics
    ///
    /// Panics if the check catalog has no preparation scenario for this check.
    ///
    /// # Errors
    ///
    /// Returns a [`ContractFailure`] when fixture preparation or observation
    /// fails, or when the write violates the conflict contract.
    async fn execute_create_conflict(&mut self) -> Result<ContractCheckOutcome, ContractFailure> {
        let id = ContractCheckId::WriteCreateConflict;
        if !self.capable(FileSystemCapability::Write) {
            return Ok(ContractCheckOutcome::NotApplicable {
                reason: "Write capability is unavailable".to_owned(),
            });
        }
        let bytes = super::write::bounded_payload(
            self.context.properties().limits().max_write_bytes(),
            b"unexpected",
            b'u',
        );
        let relative = self.context.relative_name("write-create-conflict");
        let prepared = self
            .fixture
            .prepare_write(
                crate::internal::check_catalog::specification(id)
                    .write_scenario
                    .expect("write check has a preparation scenario"),
                &relative,
                &bytes,
            )
            .await
            .map_err(|error| ContractFailure::with_source("creation conflict preparation failed", error))?;
        let case = match prepared {
            FixturePreparation::Ready(case) => case,
            FixturePreparation::Unavailable { reason } | FixturePreparation::NotApplicable { reason } => {
                return Ok(ContractCheckOutcome::Unverified { reason });
            }
        };
        let path = case.path().clone();
        self.context.record_created(path.clone());
        verify_condition(
            case.bytes() == bytes && case.options().disposition() == WriteDisposition::CreateNew,
            id,
            "creation conflict fixture changed request semantics",
        )?;
        let before = self
            .fixture
            .read_file(&path)
            .await
            .map_err(|error| ContractFailure::with_source("creation conflict initial observation failed", error))?;
        let FixtureSupport::Supported(before) = before else {
            return Ok(ContractCheckOutcome::Unverified {
                reason: "creation conflict initial content unavailable".to_owned(),
            });
        };
        verify_condition(
            before != bytes,
            id,
            "creation conflict seed must differ from requested bytes",
        )?;
        let result = crate::internal::execute_write::execute_write(
            self.fixture.file_system(),
            path.clone(),
            bytes.clone(),
            case.options().clone(),
        )
        .await;
        let failure = match result {
            Err(failure) => failure,
            Ok(_) => {
                return Err(ContractFailure::message_only("CreateNew accepted an existing target"));
            }
        };
        let error = failure.error();
        if error.kind() != FsErrorKind::AlreadyExists
            || !matches!(error.operation(), FsOperation::OpenWriter | FsOperation::CommitWriter)
            || error.path() != Some(&path)
            || error.provider() != Some(self.context.properties().info().provider_id())
        {
            return Err(ContractFailure::with_owned_source(
                "creation conflict rejection differs",
                failure,
            ));
        }
        crate::internal::finish_expected_write_failure::finish_expected_async_write_failure(
            *failure,
            id,
            &mut self.context.run.failures,
        )
        .await?;
        let observed = self
            .fixture
            .read_file(&path)
            .await
            .map_err(|error| ContractFailure::with_source("creation conflict final observation failed", error))?;
        verify_condition(
            matches!(observed, FixtureSupport::Supported(actual) if actual == before),
            id,
            "creation conflict changed the target or independent evidence is unavailable",
        )?;
        Ok(ContractCheckOutcome::RejectedAsExpected)
    }
}
