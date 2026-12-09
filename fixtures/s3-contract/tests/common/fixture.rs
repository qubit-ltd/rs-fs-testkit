// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Independent SDK-backed preparation, observation, and cleanup for S3 tests.

use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;

use futures_util::TryStreamExt;
use object_store::ObjectStore;
use object_store::ObjectStoreExt;
use object_store::path::Path as ObjectPath;
use qubit_fs::AsyncFileSystem;
use qubit_fs::Path;
use qubit_fs::metadata::ResourceVersion;
use qubit_fs::write::WriteDisposition;
use qubit_fs::write::WriteOptions;
use qubit_fs::write::WritePrecondition;
use qubit_fs_s3_contract::S3ContractConfig;
use qubit_fs_s3_contract::TestControl;
use qubit_fs_s3_contract::TestStage;
use qubit_fs_s3_contract::open_with_control;
use qubit_fs_testkit::AsyncFileSystemFixture;
use qubit_fs_testkit::AsyncWriteCancellationStage;
use qubit_fs_testkit::AsyncWriteFixtureCase;
use qubit_fs_testkit::FixtureError;
use qubit_fs_testkit::FixtureFuture;
use qubit_fs_testkit::FixturePreparation;
use qubit_fs_testkit::FixtureResult;
use qubit_fs_testkit::FixtureSupport;
use qubit_fs_testkit::WriteCancellationProbe;
use qubit_fs_testkit::WriteFixtureCase;
use qubit_fs_testkit::WriteScenario;

/// The facade and independent observer share only the underlying SDK store.
pub struct Fixture {
    pub filesystem: AsyncFileSystem,
    pub store: Arc<dyn ObjectStore>,
    pub config: S3ContractConfig,
    pub control: TestControl,
    candidates: Mutex<HashSet<ObjectPath>>,
    owned: Mutex<HashSet<ObjectPath>>,
    fail_deletes_once: Mutex<HashSet<ObjectPath>>,
    fail_delete_responses_once: Mutex<HashSet<ObjectPath>>,
    delete_attempts: Mutex<Vec<ObjectPath>>,
}

impl Fixture {
    /// Creates an isolated in-memory namespace with independent SDK access.
    #[allow(dead_code, reason = "real-service test binary uses Fixture::new instead")]
    pub fn memory(prefix: &str) -> Self {
        let store: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
        let config = S3ContractConfig {
            endpoint: "memory://".into(),
            bucket: "contract".into(),
            region: "local".into(),
            access_key_id: "test".into(),
            secret_access_key: "test".into(),
            prefix: prefix.into(),
            allow_http: false,
        };
        Self::new(config, store)
    }

    /// Uses only the explicit SDK store and records exact keys owned by this
    /// run.
    pub fn new(config: S3ContractConfig, store: Arc<dyn ObjectStore>) -> Self {
        let control = TestControl::default();
        let filesystem =
            open_with_control(config.clone(), Arc::clone(&store), control.clone()).expect("fixture facade");
        Self {
            filesystem,
            store,
            config,
            control,
            candidates: Mutex::new(HashSet::new()),
            owned: Mutex::new(HashSet::new()),
            fail_deletes_once: Mutex::new(HashSet::new()),
            fail_delete_responses_once: Mutex::new(HashSet::new()),
            delete_attempts: Mutex::new(Vec::new()),
        }
    }

    /// Injects a one-shot deletion failure for an exact key.
    #[allow(dead_code, reason = "used by the exact-key teardown regression binary")]
    pub fn fail_delete_once(&self, key: ObjectPath) {
        self.fail_deletes_once
            .lock()
            .expect("delete failure lock")
            .insert(key);
    }

    /// Injects an ambiguous response failure after the SDK deletes an exact key.
    #[allow(dead_code, reason = "used by the exact-key teardown regression binary")]
    pub fn fail_delete_response_once(&self, key: ObjectPath) {
        self.fail_delete_responses_once
            .lock()
            .expect("delete response failure lock")
            .insert(key);
    }

    /// Returns exact keys passed to the fixture's deletion operation.
    #[allow(dead_code, reason = "used by the exact-key teardown regression binary")]
    pub fn delete_attempts(&self) -> Vec<ObjectPath> {
        self.delete_attempts
            .lock()
            .expect("delete attempts lock")
            .clone()
    }

    /// Maps an already valid logical key to its isolated SDK identity.
    fn object_path(&self, path: &Path) -> FixtureResult<ObjectPath> {
        let key = format!("{}/{}", self.config.prefix, path.as_str());
        ObjectPath::parse(key).map_err(|error| FixtureError::with_source("SDK key failed", error))
    }
}

impl AsyncFileSystemFixture for Fixture {
    /// Returns the facade being tested.
    fn file_system(&self) -> &AsyncFileSystem {
        &self.filesystem
    }
    /// Maps test names without a facade operation.
    fn path(&self, relative: &str) -> FixtureResult<Path> {
        let path =
            Path::parse_literal(relative).map_err(|error| FixtureError::with_source("fixture path failed", error))?;
        self.candidates
            .lock()
            .expect("candidate key lock")
            .insert(self.object_path(&path)?);
        Ok(path)
    }
    /// Seeds directly through the SDK; facade writes cannot validate
    /// themselves.
    fn seed_file<'a>(&'a self, relative: &'a str, bytes: &'a [u8]) -> FixtureFuture<'a, FixtureSupport<Path>> {
        Box::pin(async move {
            let path = self.path(relative)?;
            let key = self.object_path(&path)?;
            let request_id = self.control.begin_create(key.to_string());
            match self
                .store
                .put_opts(
                    &key,
                    bytes::Bytes::copy_from_slice(bytes).into(),
                    object_store::PutOptions {
                        mode: object_store::PutMode::Create,
                        ..Default::default()
                    },
                )
                .await
            {
                Ok(_) => self.control.record_created(request_id),
                Err(error @ (object_store::Error::AlreadyExists { .. } | object_store::Error::Precondition { .. })) => {
                    self.control.reject_create(request_id);
                    return Err(FixtureError::with_source("independent seed failed", error));
                }
                Err(error) => {
                    return Err(FixtureError::with_source("independent seed failed", error));
                }
            }
            Ok(FixtureSupport::Supported(path))
        })
    }
    /// Reads complete stored bytes directly through the SDK.
    fn read_file<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<Vec<u8>>> {
        Box::pin(async move {
            let result = self
                .store
                .get(&self.object_path(path)?)
                .await
                .map_err(|error| FixtureError::with_source("independent get failed", error))?;
            result
                .bytes()
                .await
                .map(|bytes| FixtureSupport::Supported(bytes.to_vec()))
                .map_err(|error| FixtureError::with_source("independent body failed", error))
        })
    }
    /// Observes resource existence without invoking the facade stat method.
    fn exists_out_of_band<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<bool>> {
        Box::pin(async move {
            match self.store.head(&self.object_path(path)?).await {
                Ok(_) => Ok(FixtureSupport::Supported(true)),
                Err(object_store::Error::NotFound { .. }) => Ok(FixtureSupport::Supported(false)),
                Err(error) => Err(FixtureError::with_source("independent existence probe failed", error)),
            }
        })
    }
    /// Captures an SDK version independently of facade metadata mapping.
    fn resource_version<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<ResourceVersion>> {
        Box::pin(async move {
            let metadata = self
                .store
                .head(&self.object_path(path)?)
                .await
                .map_err(|error| FixtureError::with_source("independent head failed", error))?;
            Ok(metadata
                .e_tag
                .map(|etag| FixtureSupport::Supported(ResourceVersion::new(etag)))
                .unwrap_or(FixtureSupport::Unsupported))
        })
    }
    /// Observes SDK objects in this namespace without claiming deletion
    /// ownership.
    fn snapshot_namespace_paths(&self) -> FixtureFuture<'_, FixtureSupport<Vec<Path>>> {
        Box::pin(async move {
            let prefix = ObjectPath::parse(&self.config.prefix).unwrap();
            let entries = self
                .store
                .list(Some(&prefix))
                .try_collect::<Vec<_>>()
                .await
                .map_err(|error| FixtureError::with_source("independent snapshot failed", error))?;
            let boundary = format!("{}/", self.config.prefix);
            let paths = entries
                .iter()
                .map(|entry| {
                    let logical = entry
                        .location
                        .as_ref()
                        .strip_prefix(&boundary)
                        .ok_or_else(|| FixtureError::new("SDK snapshot escaped namespace"))?;
                    Path::parse_literal(logical)
                        .map_err(|error| FixtureError::with_source("snapshot logical path failed", error))
                })
                .collect::<FixtureResult<Vec<_>>>()?;
            Ok(FixtureSupport::Supported(paths))
        })
    }
    /// Deletes only the exact keys recorded before this fixture's operations.
    fn teardown(&self) -> FixtureFuture<'_, ()> {
        Box::pin(async move {
            self.control.release();
            self.owned.lock().expect("owned key lock").extend(
                self.control
                    .take_created_keys()
                    .into_iter()
                    .filter_map(|key| ObjectPath::parse(key).ok()),
            );
            let unresolved = {
                let owned = self.owned.lock().expect("owned key lock");
                self.candidates
                    .lock()
                    .expect("candidate key lock")
                    .difference(&owned)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            };
            if !unresolved.is_empty() {
                eprintln!(
                    "candidate keys without confirmed creation evidence were retained: {}",
                    unresolved.join(", ")
                );
            }
            let owned: Vec<_> = self.owned.lock().expect("owned key lock").iter().cloned().collect();
            let mut failures = Vec::new();
            let unresolved_creates = self.control.pending_create_keys();
            let unresolved_set = unresolved_creates.iter().cloned().collect::<HashSet<_>>();
            for key in unresolved_creates {
                failures.push(CleanupFailure {
                    operation: "resolve create ownership".into(),
                    key,
                    source: None,
                });
            }
            for key in owned {
                if unresolved_set.contains(key.as_ref()) {
                    continue;
                }
                self.delete_attempts
                    .lock()
                    .expect("delete attempts lock")
                    .push(key.clone());
                let failed_before_sdk = self
                    .fail_deletes_once
                    .lock()
                    .expect("delete failure lock")
                    .remove(&key);
                let failed_after_sdk = self
                    .fail_delete_responses_once
                    .lock()
                    .expect("delete response failure lock")
                    .remove(&key);
                let result = if failed_before_sdk {
                    Err(object_store::Error::Generic {
                        store: "fixture",
                        source: Box::new(std::io::Error::other(
                            "injected exact-key delete failure before SDK request",
                        )),
                    })
                } else {
                    match self.store.delete(&key).await {
                        Ok(()) if failed_after_sdk => Err(object_store::Error::Generic {
                            store: "fixture",
                            source: Box::new(std::io::Error::other(
                                "injected ambiguous exact-key delete response failure",
                            )),
                        }),
                        result => result,
                    }
                };
                match result {
                    Ok(()) | Err(object_store::Error::NotFound { .. }) => {
                        self.owned.lock().expect("owned key lock").remove(&key);
                    }
                    Err(error) => {
                        if !failed_before_sdk {
                            // An SDK error may follow a successful delete.
                            // Retrying by key could remove a replacement.
                            self.owned.lock().expect("owned key lock").remove(&key);
                        }
                        failures.push(CleanupFailure {
                            operation: "delete".into(),
                            key: key.to_string(),
                            source: Some(error),
                        });
                    }
                }
            }
            if failures.is_empty() {
                Ok(())
            } else {
                let summary = failures
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                Err(FixtureError::with_source(
                    summary,
                    CleanupFailures(failures),
                ))
            }
        })
    }

    /// Prepares supported conditional requests through the independent SDK.
    fn prepare_write<'a>(
        &'a self,
        scenario: WriteScenario,
        relative: &'a str,
        bytes: &'a [u8],
    ) -> FixtureFuture<'a, FixturePreparation<WriteFixtureCase>> {
        Box::pin(async move {
            let path = self.path(relative)?;
            let options = match scenario {
                WriteScenario::Create | WriteScenario::Abort => {
                    WriteOptions::default().with_disposition(WriteDisposition::CreateNew)
                }
                WriteScenario::CreateConflict => {
                    let FixtureSupport::Supported(_) = self.seed_file(relative, b"a").await? else {
                        return Ok(FixturePreparation::Unavailable {
                            reason: "SDK seed unavailable".into(),
                        });
                    };
                    WriteOptions::default().with_disposition(WriteDisposition::CreateNew)
                }
                WriteScenario::IfAbsent => WriteOptions::default().with_precondition(WritePrecondition::IfAbsent),
                WriteScenario::IfMatch => {
                    let FixtureSupport::Supported(_) = self.seed_file(relative, b"before").await? else {
                        return Ok(FixturePreparation::Unavailable {
                            reason: "SDK seed unavailable".into(),
                        });
                    };
                    let FixtureSupport::Supported(version) = self.resource_version(&path).await? else {
                        return Ok(FixturePreparation::Unavailable {
                            reason: "SDK has no ETag".into(),
                        });
                    };
                    WriteOptions::default().with_precondition(WritePrecondition::IfMatch(version))
                }
                _ => {
                    return Ok(FixturePreparation::Unavailable {
                        reason: "single-PUT fixture does not support this write scenario".into(),
                    });
                }
            };
            Ok(FixturePreparation::Ready(WriteFixtureCase::new(
                path,
                bytes.to_vec(),
                options,
            )))
        })
    }

    /// Supplies a known noncurrent version; ETags observed from SDK remain
    /// separate.
    fn stale_resource_version<'a>(&'a self, path: &'a Path) -> FixtureFuture<'a, FixtureSupport<ResourceVersion>> {
        Box::pin(async move {
            let FixtureSupport::Supported(current) = self.resource_version(path).await? else {
                return Ok(FixtureSupport::Unsupported);
            };
            Ok(FixtureSupport::Supported(ResourceVersion::new(format!(
                "{}-stale",
                current.as_ref()
            ))))
        })
    }

    /// Arms an adapter boundary and supplies an independently observable
    /// target.
    fn prepare_write_cancellation<'a>(
        &'a self,
        stage: AsyncWriteCancellationStage,
        relative: &'a str,
    ) -> FixtureFuture<'a, FixtureSupport<Box<dyn WriteCancellationProbe>>> {
        Box::pin(async move {
            let path = self.path(relative)?;
            self.control.arm(match stage {
                AsyncWriteCancellationStage::Open => TestStage::Open,
                AsyncWriteCancellationStage::Write => TestStage::Write,
                AsyncWriteCancellationStage::Flush => TestStage::Flush,
                AsyncWriteCancellationStage::Commit => TestStage::BeforePut,
            });
            let key = self.object_path(&path)?;
            let probe: Box<dyn WriteCancellationProbe> = Box::new(S3WriteProbe {
                case: AsyncWriteFixtureCase::new(
                    path,
                    b"cancel probe".to_vec(),
                    WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
                ),
                store: Arc::clone(&self.store),
                key,
                control: self.control.clone(),
            });
            Ok(FixtureSupport::Supported(probe))
        })
    }
}

#[derive(Debug)]
struct CleanupFailure {
    operation: String,
    key: String,
    source: Option<object_store::Error>,
}

impl fmt::Display for CleanupFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.source {
            Some(source) => write!(formatter, "{} {}: {source}", self.operation, self.key),
            None => write!(
                formatter,
                "{} {}: ownership unconfirmed; retained",
                self.operation,
                self.key
            ),
        }
    }
}

#[derive(Debug)]
/// Aggregates cleanup failures while retaining each original SDK error.
pub struct CleanupFailures(Vec<CleanupFailure>);

impl CleanupFailures {
    /// Returns every original SDK error that caused a cleanup failure.
    pub fn sources(&self) -> impl Iterator<Item = &(dyn Error + 'static)> {
        self.0.iter().filter_map(|failure| {
            failure
                .source
                .as_ref()
                .map(|error| error as &(dyn Error + 'static))
        })
    }
}

impl fmt::Display for CleanupFailures {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, failure) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("; ")?;
            }
            failure.fmt(formatter)?;
        }
        Ok(())
    }
}

impl Error for CleanupFailures {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.sources().next()
    }
}

/// Stage acknowledgement and target observation never consult facade state.
struct S3WriteProbe {
    case: AsyncWriteFixtureCase,
    store: Arc<dyn ObjectStore>,
    key: ObjectPath,
    control: TestControl,
}
impl WriteCancellationProbe for S3WriteProbe {
    fn case(&self) -> &AsyncWriteFixtureCase {
        &self.case
    }
    fn poll_reached(&self, cx: &mut std::task::Context<'_>) -> std::task::Poll<FixtureResult<()>> {
        self.control.poll_reached(cx).map(Ok)
    }
    fn accepted_bytes(&self) -> FixtureResult<u64> {
        Ok(self.control.accepted_bytes())
    }
    fn observe_target(&self) -> FixtureFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            match self.store.get(&self.key).await {
                Ok(result) => result
                    .bytes()
                    .await
                    .map(|bytes| Some(bytes.to_vec()))
                    .map_err(|error| FixtureError::with_source("SDK target body observation failed", error)),
                Err(object_store::Error::NotFound { .. }) => Ok(None),
                Err(error) => Err(FixtureError::with_source("SDK target observation failed", error)),
            }
        })
    }
    fn disarm(&self) -> FixtureResult<()> {
        self.control.release();
        Ok(())
    }
}
