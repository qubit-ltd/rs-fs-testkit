# qubit-fs-testkit

[![Rust CI](https://github.com/qubit-ltd/rs-fs-testkit/actions/workflows/ci.yml/badge.svg)](https://github.com/qubit-ltd/rs-fs-testkit/actions/workflows/ci.yml)
[![Coverage](https://img.shields.io/endpoint?url=https://qubit-ltd.github.io/rs-fs-testkit/coverage-badge.json)](https://qubit-ltd.github.io/rs-fs-testkit/coverage/)
[![Crates.io](https://img.shields.io/crates/v/qubit-fs-testkit.svg?color=blue)](https://crates.io/crates/qubit-fs-testkit)
[![Rust](https://img.shields.io/badge/rust-1.100.1+-blue.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
[![中文文档](https://img.shields.io/badge/文档-中文版-blue.svg)](README.zh_CN.md)

`qubit-fs-testkit` provides reusable, capability-driven contracts for
`qubit-fs` 0.4 provider implementations. The current source checkout is version
0.9.3; it is not yet published. As checked on 2026-11-23, crates.io lists
`qubit-fs` 0.3.3 and `qubit-fs-testkit` 0.9.2 as the latest available versions;
published testkit 0.9.1 and 0.9.2 target `qubit-fs` 0.3. A compatible registry
pair is not available yet.
Add it to a provider's development
dependencies, supply an isolated fixture, and run the synchronous or
runtime-neutral asynchronous suite without putting test support in production
dependency graphs.

## Installation

```bash
cargo add --dev qubit-fs-testkit --path ../rs-fs-testkit
```

The sibling layout is `../rs-fs` and `../rs-fs-testkit`, relative to the provider
crate. While using these unpublished sources, the provider and testkit must both
resolve `qubit-fs` to the same `../rs-fs` checkout; a registry `qubit-fs` and a
path `qubit-fs` are different Rust types even at the same version. The registry
releases 0.9.1 and 0.9.2 depend on `qubit-fs` 0.3 and cannot be used with a 0.4
provider. For the current 0.9.3 candidate, use the sibling source command above
and declare both `qubit-fs = { path = "../rs-fs" }` and
`qubit-fs-testkit = { path = "../rs-fs-testkit" }` in the provider manifests;
both crates must resolve the same facade checkout. After `qubit-fs` 0.4 and
compatible testkit 0.9.3 are published, use `qubit-fs = "0.4"` and
`qubit-fs-testkit = "=0.9.3"`. The synchronous suite needs no feature; add
`--features async` when using the asynchronous suite.

## Quick Start

You are shipping a provider and need an isolated fixture to check its advertised
capabilities. The provider already depends on `qubit-fs` 0.4; add the testkit
only as a development dependency:

```toml
[dependencies]
qubit-fs = { path = "../rs-fs" }

[dev-dependencies]
qubit-fs-testkit = { version = "0.9.3", path = "../rs-fs-testkit" }
```

Implement `FileSystemFixture` around the provider's isolated facade. Its
`file_system()` returns the configured `FileSystem` whose
`FileSystemProperties` the suite checks; `path()` maps suite names into the
fixture namespace, and independent hooks seed, read, observe, and tear down
resources. The complete executable example is
[`fs_testkit_contract.rs`](https://github.com/qubit-ltd/rs-fs-local/blob/main/examples/fs_testkit_contract.rs).
It shows a rooted local facade, independent native-file observations, and the
`run_all().assert_satisfied()` assertion. The command below builds and runs the
example; a provider contract violation makes that assertion fail:

```bash
cargo run --manifest-path ../rs-fs-local/Cargo.toml --example fs_testkit_contract
```

The example's fixture type is `RootedFixture`. The linked `RootedFixture` independently prepares and observes native copy, so its
`CopyNativeNonEmpty` check is expected to be `Passed`. It does not provide the
`RandomAccessIdentity` observation required by some providers. A fresh suite checks
the provider's `FileSystemProperties` in its first phase; use a separate fixture
and suite for another run:

```rust,ignore
use qubit_fs_testkit::FileSystemContract;
use qubit_fs_testkit::FileSystemContractSuite;

let fixture = RootedFixture::new();
let mut suite = FileSystemContractSuite::new(&fixture);
suite
    .run_contract(FileSystemContract::Properties)
    .assert_satisfied();

let fixture = RootedFixture::new();
let mut suite = FileSystemContractSuite::new(&fixture);
suite.run_all().assert_satisfied();
```

For an asynchronous provider, implement `AsyncFileSystemFixture` and supply the
provider runtime's future runner to the registration macro. Its development
dependency enables the feature explicitly:

```toml
[dependencies]
qubit-fs = { path = "../rs-fs" }

[dev-dependencies]
qubit-fs-testkit = { version = "0.9.3", path = "../rs-fs-testkit", features = ["async"] }
```

The suite follows advertised capabilities. It checks supported behavior and
structured rejection of unavailable operations. A positive behavior requirement
needs `Passed` evidence; `RejectedAsExpected` proves a rejection claim only.
Inapplicable checks and missing optional instrumentation remain explicit in the report.

The default assertion accepts a missing optional probe only when the report records
a non-empty `SkippedOptional` reason. This means the run's
required checks passed, while `run.all_applicable_checks_verified()` remains
false until every applicable optional probe has evidence. Use
`run.assert_satisfied_with(&[check_id])` when a particular optional probe is a
release requirement; any executed probe failure still fails the run.

## Why This Project Exists

Each `qubit-fs` provider must show that declared capabilities match real
filesystem behavior—preflight rejection, structured limits, publication
outcomes, and cleanup. Rebuilding that matrix in every crate duplicates effort
and drifts from the shared contract. `qubit-fs-testkit` centralizes
capability-driven checks behind fixtures and registration macros so validation
stays in development dependencies and out of production graphs.

## What It Provides

- `FileSystemFixture` and `AsyncFileSystemFixture` for an isolated facade and
  provider-specific path mapping; optional hooks support setup and observations
  outside the operation under test.
- Borrowed `run_all()` and `run_contract(...)` entry points on both suites.
  The suite retains the `ContractRun`, including check evidence and cleanup
  failures. Call `run.assert_satisfied()` to enforce the complete result.
- Registration macros that create one isolated, cleanup-safe test per named
  `FileSystemContract` phase. Their optional `required_checks` callback can
  require selected optional evidence for each phase; omitting it preserves the
  existing default policy.
- Contracts for facade properties, core operations, capability preflight,
  structured error context, cleanup, and supported optional operations. Both
  suites cover every `FileSystemCapability`, including ranges, conditions,
  checksums, representations, copy policies, required guarantees, and temporary
  resource persistence.
- `CopyNativeNonEmpty` independently verifies non-empty native copy results;
  see the [user guide](doc/user_guide.md) for optional and required modes.
- `prepare_copy_cancellation` and `prepare_write_cancellation` provide optional
  stage-acknowledged probes. The suite verifies cancellation state, explicit
  recovery, and independent publication evidence. Missing probes can be
  required with `run.assert_satisfied_with(&[check_id])`; executed failures
  always fail the run.
- Random-access checks run in the `Read` phase. `RandomAccessBounds` covers
  empty reads, EOF, clipping, overflow, and reader reuse after an error;
  `RandomAccessRangeLimit` independently checks a finite declared maximum.
  Async cancellation passes only when the suite observes `Pending` at the
  injected gate. See the [user guide](doc/user_guide.md) for probe limits,
  evidence outcomes, and requiring both checks when complete boundary evidence
  is needed.

Provider crates remain responsible for their own platform behavior, path
encoding, security boundaries, service registration, and capabilities outside
the suite's current coverage.

## Learn More

- [English user guide](doc/user_guide.md)
- [中文用户手册](doc/user_guide.zh_CN.md)
- [English design](doc/file_system_testkit_design.md)
- [中文设计](doc/file_system_testkit_design.zh_CN.md)
- [API documentation](https://docs.rs/qubit-fs-testkit)
- [中文 README](README.zh_CN.md)

The unpublished 0.9.3 source targets `qubit-fs` 0.4. Published 0.9.1 and
0.9.2 target `qubit-fs` 0.3; version 0.7 targeted 0.2;
historical list, cancellation, and recovery details are distinguished in the
[user guide](doc/user_guide.md).

## Testing

```bash
# Run tests with the default feature set
cargo test

# Run tests with all declared features
cargo test --all-features

# Project CI checks
./.infra/bin/ci-check.sh

# Check code coverage
./.infra/bin/coverage.sh
```

## License

Copyright (c) 2025 - 2026. Haixing Hu. All rights reserved.

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for the
full license text.

## Contributing

Contributions are welcome. Please follow the Rust API guidelines, keep public
API documentation and tests current, and run `./.infra/bin/align-ci.sh` to format code and
`./.infra/bin/ci-check.sh` to satisfy CI requirements before submitting a pull request.

## Author

**Haixing Hu** - *Qubit Co. Ltd.*

Repository: [https://github.com/qubit-ltd/rs-fs-testkit](https://github.com/qubit-ltd/rs-fs-testkit)
