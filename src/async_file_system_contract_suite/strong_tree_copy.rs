// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Independently prepared tree copy publication guarantees.

use qubit_fs as qfs;
use qubit_fs::copy::CopyFailureState;
use qubit_fs::copy::CopyOptions;
use qubit_fs::error::FsErrorKind;
use qubit_fs::error::FsOperation;
use qubit_fs::metadata::AchievedAtomicity;
use qubit_fs::metadata::AtomicityRequirement;
use qubit_fs::metadata::DurabilityRequirement;
use qubit_fs::metadata::FileSystemCapability;

use crate::AsyncFileSystemContractSuite;
use crate::ContractCheckId;
use crate::ContractCheckOutcome;
use crate::ContractFailure;
use crate::CopyScenario;
use crate::FixturePreparation;
use crate::FixtureSupport;
use crate::internal::copy_statistics::copy_count_matches;
use crate::internal::verify_condition;

impl AsyncFileSystemContractSuite<'_> {
    /// Verifies one required tree-copy guarantee using independent filesystem
    /// observations.
    ///
    /// Unsupported guarantees must be rejected without changing the target;
    /// supported guarantees must publish the prepared tree with the requested
    /// atomicity or durability and preserve the observed contents.
    ///
    /// # Parameters
    ///
    /// * `id` - Catalog entry identifying the tree-copy guarantee to check.
    ///
    /// # Returns
    ///
    /// `Ok(())` after recording the result, including when the check is not
    /// applicable or cannot be independently verified.
    ///
    /// # Errors
    ///
    /// Returns a contract failure when preparation, copy execution, or an
    /// observed guarantee does not match the selected contract.
    pub(super) async fn check_strong_tree_copy(&mut self, id: ContractCheckId) -> Result<(), ContractFailure> {
        self.context.begin_check(id);
        let spec = crate::internal::check_catalog::specification(id);
        let scenario = spec.copy_scenario.expect("tree-copy check has no catalog scenario");
        let (capability, options) = match scenario {
            CopyScenario::AtomicTree => (
                FileSystemCapability::AtomicTreeCopy,
                CopyOptions::tree().with_atomicity(AtomicityRequirement::Required),
            ),
            CopyScenario::DurableTree => (
                FileSystemCapability::DurableTreeCopy,
                CopyOptions::tree().with_durability(DurabilityRequirement::Required),
            ),
            _ => {
                return Err(ContractFailure::message_only("selected check is not a tree-copy guarantee").at(id));
            }
        };
        if !self.capable(FileSystemCapability::Copy) {
            self.context.record_check(
                id,
                Some(capability),
                ContractCheckOutcome::NotApplicable {
                    reason: "Copy capability is unavailable".to_owned(),
                },
            );
            return Ok(());
        }
        let source_relative = self.context.relative_name("strong-copy-source");
        let target_relative = self.context.relative_name("strong-copy-target");
        if !self.capable(capability) {
            let source = self
                .fixture
                .path(&source_relative)
                .map_err(|error| ContractFailure::with_source("strong copy source path failed", error).at(id))?;
            let target = self
                .fixture
                .path(&target_relative)
                .map_err(|error| ContractFailure::with_source("strong copy target path failed", error).at(id))?;
            let failure = match crate::internal::execute_copy::execute_copy(
                self.fixture.file_system(),
                source.clone(),
                target.clone(),
                options,
            )
            .await
            {
                Err(failure) => failure,
                Ok(_) => {
                    return Err(ContractFailure::message_only("unavailable copy guarantee succeeded").at(id));
                }
            };
            let error = failure.error();
            if error.kind() != FsErrorKind::RequirementNotMet
                || error.operation() != FsOperation::Copy
                || error.required_capability() != Some(capability)
                || error.path() != Some(&source)
                || error.target() != Some(&target)
                || error.provider() != Some(self.context.properties().info().provider_id())
                || failure.failure().state() != CopyFailureState::Unchanged
            {
                return Err(ContractFailure::with_owned_source("strong copy rejection differs", *failure).at(id));
            }
            self.context
                .record_check(id, Some(capability), ContractCheckOutcome::RejectedAsExpected);
            return Ok(());
        }
        let bytes = b"strong copy contents";
        let prepared = self
            .fixture
            .prepare_copy(scenario, &source_relative, &target_relative, bytes)
            .await
            .map_err(|error| ContractFailure::with_source("strong copy preparation failed", error).at(id))?;
        let case = match prepared {
            FixturePreparation::Ready(case) => case,
            FixturePreparation::Unavailable { reason } | FixturePreparation::NotApplicable { reason } => {
                self.context
                    .record_check(id, Some(capability), ContractCheckOutcome::Unverified { reason });
                return Ok(());
            }
        };
        let (source, target, prepared_options) = case.into_parts();
        verify_condition(
            source != target && prepared_options == options,
            id,
            "strong copy preparation changed required request semantics",
        )?;
        let sub = qfs::path::RelativePath::parse("sub").expect("static tree child path must be valid");
        let child = qfs::path::RelativePath::parse("sub/child").expect("static tree child path must be valid");
        let source_sub = source.join(&sub);
        let source_child = source.join(&child);
        let target_sub = target.join(&sub);
        let target_child = target.join(&child);
        for path in [&source, &source_sub] {
            let observed = self.fixture.exists_out_of_band(path).await.map_err(|error| {
                ContractFailure::with_source("tree initial directory observation failed", error).at(id)
            })?;
            let FixtureSupport::Supported(exists) = observed else {
                self.context.record_check(
                    id,
                    Some(capability),
                    ContractCheckOutcome::Unverified {
                        reason: "independent tree directory observation unavailable".to_owned(),
                    },
                );
                return Ok(());
            };
            verify_condition(exists, id, "tree source directory was not prepared")?;
            self.context.record_created(path.clone());
        }
        let source_before = self
            .fixture
            .read_file(&source_child)
            .await
            .map_err(|error| ContractFailure::with_source("strong copy source observation failed", error).at(id))?;
        let target_before = self.fixture.exists_out_of_band(&target).await.map_err(|error| {
            ContractFailure::with_source("strong copy destination observation failed", error).at(id)
        })?;
        let (FixtureSupport::Supported(actual), FixtureSupport::Supported(exists)) = (source_before, target_before)
        else {
            self.context.record_check(
                id,
                Some(capability),
                ContractCheckOutcome::Unverified {
                    reason: "strong copy requires independent source bytes and target absence".to_owned(),
                },
            );
            return Ok(());
        };
        verify_condition(actual == bytes && !exists, id, "strong copy initial state differs")?;
        self.context.record_created(source_child.clone());
        for path in [&target_sub, &target_child] {
            let observed =
                self.fixture.exists_out_of_band(path).await.map_err(|error| {
                    ContractFailure::with_source("tree target child observation failed", error).at(id)
                })?;
            let FixtureSupport::Supported(false) = observed else {
                self.context.record_check(
                    id,
                    Some(capability),
                    ContractCheckOutcome::Unverified {
                        reason: "independent target child absence evidence unavailable".to_owned(),
                    },
                );
                return Ok(());
            };
        }
        self.context.record_created(target.clone());
        self.context.record_created(target_sub.clone());
        self.context.record_created(target_child.clone());
        let outcome = crate::internal::execute_copy::execute_copy(
            self.fixture.file_system(),
            source.clone(),
            target.clone(),
            options,
        )
        .await
        .map_err(|error| ContractFailure::with_owned_source("strong copy execution failed", *error).at(id))?;
        let achieved = match scenario {
            CopyScenario::AtomicTree => outcome.atomicity() == AchievedAtomicity::Atomic,
            CopyScenario::DurableTree => outcome.durable(),
            _ => false,
        };
        verify_condition(achieved, id, "copy did not achieve its required publication guarantee")?;
        verify_condition(
            outcome.stats().bytes == bytes.len() as u64
                && copy_count_matches(outcome.stats().files, outcome.stats().objects, 1)
                && copy_count_matches(outcome.stats().directories, outcome.stats().prefixes, 2)
                && outcome.stats().symlinks == 0
                && outcome.stats().skipped == 0
                && outcome.stats().failed == 0
                && outcome.stats().overwritten == 0,
            id,
            "strong tree copy statistics differ",
        )?;
        for path in [&source, &source_sub, &target, &target_sub] {
            let observed = self.fixture.exists_out_of_band(path).await.map_err(|error| {
                ContractFailure::with_source("tree final directory observation failed", error).at(id)
            })?;
            verify_condition(
                matches!(observed, FixtureSupport::Supported(true)),
                id,
                "tree copy lost a source or target directory",
            )?;
        }
        for path in [&source_child, &target_child] {
            let observed =
                self.fixture.read_file(path).await.map_err(|error| {
                    ContractFailure::with_source("strong copy final observation failed", error).at(id)
                })?;
            verify_condition(
                matches!(observed, FixtureSupport::Supported(actual) if actual == bytes),
                id,
                "strong copy changed source or published incorrect target contents",
            )?;
        }
        self.context
            .record_check(id, Some(capability), ContractCheckOutcome::Passed);
        Ok(())
    }
}
