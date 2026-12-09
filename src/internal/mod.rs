// =============================================================================
//    Copyright (c) 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Private helpers shared by filesystem contract assertions.

mod assertions;
#[cfg(feature = "async")]
pub(crate) mod async_operation_recovery_guard;
#[cfg(feature = "async")]
pub(crate) mod async_writer_recovery_guard;
#[cfg(feature = "async")]
mod catch_unwind_future;
pub(crate) mod check_catalog;
pub(crate) mod check_spec;
pub(crate) mod cleanup_failure;
#[cfg(feature = "async")]
pub(crate) mod copy_conflict_cleanup_guard;
pub(crate) mod copy_statistics;
#[cfg(feature = "async")]
pub(crate) mod execute_copy;
#[cfg(feature = "async")]
pub(crate) mod execute_write;
pub(crate) mod limit_probe_plan;
#[cfg(feature = "async")]
pub(crate) mod probe_disarm_guard;
pub(crate) mod property_expectations;
pub(crate) mod read_expectations;
pub(crate) mod tracked_resource;

pub(crate) use assertions::verify_condition;
pub(crate) use assertions::verify_fs_error;
pub(crate) use assertions::verify_missing_error;
#[cfg(feature = "async")]
pub(crate) use catch_unwind_future::catch_unwind_future;

mod verify_open_failure;
pub(crate) use verify_open_failure::verify_open_failure;
mod verify_rename_preflight;
pub(crate) use verify_rename_preflight::is_expected_unavailable_rename;

pub(crate) mod finish_expected_write_failure;

#[cfg(feature = "async")]
pub(crate) mod expected_write_cleanup_guard;
