// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::collections::HashMap;

/// Create requests are transferred and snapshotted under one lock.
#[derive(Default)]
pub(in crate::test_control) struct CreateLedger {
    /// Exact keys whose PUT was confirmed successful by the SDK.
    pub(in crate::test_control) created_keys: HashMap<String, String>,
    /// Create requests that were dispatched but not confirmed or rejected.
    pub(in crate::test_control) pending_creates: HashMap<u64, (String, String)>,
}
