// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;

use super::gate::Gate;

/// Create requests are transferred and snapshotted under one lock.
#[derive(Default)]
pub(in crate::test_control) struct CreateLedger {
    /// Exact keys whose PUT was confirmed successful by the SDK.
    pub(in crate::test_control) created_keys: HashSet<String>,
    /// Create requests that were dispatched but not confirmed or rejected.
    pub(in crate::test_control) pending_creates: HashMap<u64, String>,
}

/// Shared counters and gate state used by a test control handle.
#[derive(Default)]
pub(in crate::test_control) struct ControlState {
    /// Explicitly controlled adapter gate.
    pub(in crate::test_control) gate: Mutex<Gate>,
    /// Number of SDK PUT dispatches.
    pub(in crate::test_control) puts: AtomicUsize,
    /// Bytes acknowledged since the most recent arm.
    pub(in crate::test_control) accepted: AtomicUsize,
    /// Number of abort futures polled.
    pub(in crate::test_control) aborts: AtomicUsize,
    /// Confirmed and unresolved create state sharing one transition boundary.
    pub(in crate::test_control) create_ledger: Mutex<CreateLedger>,
    /// Next create request identity.
    pub(in crate::test_control) next_create_id: AtomicU64,
    /// Whether the next abort should fail.
    pub(in crate::test_control) fail_abort: AtomicBool,
}
