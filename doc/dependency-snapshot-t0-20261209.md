# T0 dependency snapshot (2026-12-09)

## Candidate identity and relative paths

- Testkit baseline: `2b067042b2fcd4d979965b2cba04caacfe79b7c6` at `/home/starfish/.local/share/agent-worktrees/c45d2d43-f8db-4ba0-8cdd-292b26d25789-round-2/layout/workers/t0`.
- Fixed core candidate: `81c7372c88891ff953b55738cf6db7a98c460ae6` at `/home/starfish/.local/share/agent-worktrees/c45d2d43-f8db-4ba0-8cdd-292b26d25789-round-2/layout/workers/rs-fs`. The worktree was clean. The local `dev-starfish` ref and `origin/dev-starfish` both pointed to this SHA; `git ls-remote origin refs/heads/dev-starfish` returned the same SHA, so the candidate is remotely obtainable.
- Root manifest dependency `../rs-fs` resolves to the fixed core candidate. S3 manifest dependency `../../../rs-fs` resolves to the same directory. Locked metadata for all four configurations reports `qubit-fs` version `0.4.0` from that core worktree.

## Lock generation

All Cargo commands used the injected target directory `/data_nvme/cargo/target/paseo/c45d2d43-f8db-4ba0-8cdd-292b26d25789/t0-e7fcf8fd814aecc135a053b3` and ran serially.

- `cargo update --dry-run --verbose` (root): exit 0; Rust 1.94-compatible resolution proposed only `qubit-redact 0.10.6 -> 0.11.2`; lockfile was not written by the dry run.
- `cargo update --dry-run --verbose --manifest-path fixtures/s3-contract/Cargo.toml`: exit 0; same `qubit-redact` update; `generic-array 0.14.7` remained unchanged (0.14.9 available); lockfile was not written by the dry run.
- `cargo update --verbose` (root): exit 0; updated `qubit-redact` to 0.11.2.
- `cargo update --verbose --manifest-path fixtures/s3-contract/Cargo.toml`: exit 0; updated `qubit-redact` to 0.11.2.
- A post-generation root `cargo update --dry-run --verbose` exited 0 and reported zero packages to update.

Only `qubit-redact` version/checksum changed in each lock. No dependency constraints or manifests changed.

## Resolved dependency versions and sources

| Package | Version | Source |
| --- | --- | --- |
| `qubit-fs` | 0.4.0 | fixed local core candidate above |
| `qubit-io` | 0.19.6 | crates.io |
| `qubit-budget` | 0.10.5 | crates.io |
| `qubit-operation` | 0.3.2 | crates.io |
| `qubit-redact` | 0.11.2 | crates.io |
| `object_store` | 0.14.2 | crates.io; S3 fixture only |

## Locked metadata

Each command below exited 0 with `--locked --format-version 1`. The root package is `qubit-fs-testkit 0.9.3`. Package feature lists are Cargo's resolved features for that invocation. Registry packages listed above use the crates.io index source.

| Manifest/configuration | `qubit-fs-testkit` features | `qubit-fs` features | Other relevant resolved features |
| --- | --- | --- | --- |
| Root default | `default` | none | `qubit-io`: `default`; `qubit-budget`: `default`; `qubit-operation`: `default`; `qubit-redact`: `default,uri`; `object_store`: absent |
| Root `--no-default-features` | none | none | `qubit-io`: `default`; `qubit-budget`: `default`; `qubit-operation`: `default`; `qubit-redact`: `default,uri`; `object_store`: absent |
| Root `--no-default-features --features async` | `async` | `async` | `qubit-io`: `default`; `qubit-budget`: `default`; `qubit-operation`: `default`; `qubit-redact`: `default,uri`; `object_store`: absent |
| `fixtures/s3-contract/Cargo.toml` | `async` | `async` | `qubit-io`: `default`; `qubit-budget`: `default`; `qubit-operation`: `default`; `qubit-redact`: `default,uri`; `object_store`: `aws,aws-base,aws-lc-rs,base64,cloud-base,crc-fast,default,form_urlencoded,fs,http-body-util,hyper,md-5,nix,quick-xml,rand,reqwest,rustls-pki-types,serde,serde_json,serde_urlencoded,tokio,walkdir,windows-sys` |

Commands:

- `cargo metadata --locked --format-version 1`
- `cargo metadata --locked --format-version 1 --no-default-features`
- `cargo metadata --locked --format-version 1 --no-default-features --features async`
- `cargo metadata --locked --format-version 1 --manifest-path fixtures/s3-contract/Cargo.toml`

The generated root and S3 lockfiles both resolve and consume the fixed local core candidate. No code, manifest, or dependency-source changes were made.
