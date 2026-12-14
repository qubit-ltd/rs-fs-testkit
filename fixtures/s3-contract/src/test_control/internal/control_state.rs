// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

use std::sync::Mutex;

use qubit_atomic::Atomic;

use super::create_ledger::CreateLedger;
use super::gate::Gate;

/// Shared counters and gate state used by a test control handle.
#[derive(Default)]
pub(in crate::test_control) struct ControlState {
    /// Explicitly controlled adapter gate.
    pub(in crate::test_control) gate: Mutex<Gate>,
    /// Number of SDK PUT dispatches.
    pub(in crate::test_control) puts: Atomic<usize>,
    /// Bytes acknowledged since the most recent arm.
    pub(in crate::test_control) accepted: Atomic<usize>,
    /// Number of abort futures polled.
    pub(in crate::test_control) aborts: Atomic<usize>,
    /// Confirmed and unresolved create state sharing one transition boundary.
    pub(in crate::test_control) create_ledger: Mutex<CreateLedger>,
    /// Whether the next abort should fail.
    pub(in crate::test_control) fail_abort: Atomic<bool>,
}
