// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Independent SDK-backed S3 contract fixture.

pub mod fixture;

pub use fixture::Fixture;

#[allow(dead_code, reason = "shared test module also compiled by listing-only binaries")]
pub mod recovery_matrix;

#[allow(dead_code, reason = "shared test module also compiled by cleanup-only binaries")]
pub mod http_support;

#[allow(dead_code, reason = "shared test module also compiled by unrelated S3 binaries")]
pub mod exact_key_cleanup;

#[allow(
    dead_code,
    reason = "shared module also compiled by binaries without recovery teardown tests"
)]
pub mod failure_preservation;
