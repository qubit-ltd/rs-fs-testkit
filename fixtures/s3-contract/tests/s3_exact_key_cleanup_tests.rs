// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================

mod common;

use std::error::Error;
use std::io;
use std::panic;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::FutureExt;
use object_store::ObjectStore;
use object_store::ObjectStoreExt;
use object_store::memory::InMemory;
use object_store::path::Path;
use qubit_fs_testkit::AsyncFileSystemFixture;

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> (String, String) {
    use tokio::io::AsyncReadExt;

    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let count = socket.read(&mut chunk).await.expect("HTTP request");
        assert!(count > 0, "HTTP request ended before its body");
        bytes.extend_from_slice(&chunk[..count]);
        let Some(boundary) = bytes.windows(4).position(|part| part == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&bytes[..boundary].to_ascii_lowercase()).into_owned();
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map(str::trim)
            .map(str::parse::<usize>)
            .transpose()
            .expect("valid content length")
            .unwrap_or(0);
        if bytes.len() >= boundary + 4 + length {
            return (
                headers,
                String::from_utf8_lossy(&bytes[boundary + 4..boundary + 4 + length]).into_owned(),
            );
        }
    }
}

fn marker_from_put(headers: &str) -> String {
    headers
        .lines()
        .find_map(|line| line.strip_prefix("x-amz-meta-qubit-fixture-create-id:"))
        .expect("fixture create marker")
        .trim()
        .to_owned()
}

async fn respond(socket: &mut tokio::net::TcpStream, response: &[u8]) {
    use tokio::io::AsyncWriteExt;
    socket.write_all(response).await.expect("HTTP response");
}

async fn respond_owned_head(socket: &mut tokio::net::TcpStream, marker: &str) {
    respond(
        socket,
        format!("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nETag: \"owned\"\r\nLast-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\nx-amz-meta-qubit-fixture-create-id: {marker}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await;
}

fn local_s3_config(
    address: std::net::SocketAddr,
    prefix: &str,
) -> qubit_fs_s3_contract::S3ContractConfig {
    qubit_fs_s3_contract::S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: prefix.into(),
        allow_http: true,
    }
}

fn local_s3_store(config: &qubit_fs_s3_contract::S3ContractConfig) -> Arc<dyn ObjectStore> {
    Arc::new(
        object_store::aws::AmazonS3Builder::new()
            .with_endpoint(&config.endpoint)
            .with_allow_http(true)
            .with_bucket_name(&config.bucket)
            .with_region(&config.region)
            .with_access_key_id(&config.access_key_id)
            .with_secret_access_key(&config.secret_access_key)
            .with_retry(object_store::RetryConfig {
                max_retries: 0,
                ..Default::default()
            })
            .build()
            .expect("local HTTP S3 SDK client"),
    )
}

async fn put(store: &dyn ObjectStore, key: &Path) {
    store
        .put(key, Bytes::from_static(b"owned").into())
        .await
        .unwrap();
}

async fn exists(store: &dyn ObjectStore, key: &Path) -> bool {
    store.head(key).await.is_ok()
}

#[tokio::test]
async fn test_successful_verification_cleans_owned_keys_and_keeps_sentinel() {
    let store = Arc::new(InMemory::new());
    let owned = [Path::from("owned/a"), Path::from("owned/b")];
    let sentinel = Path::from("other/sentinel");
    for key in owned.iter().chain(std::iter::once(&sentinel)) {
        put(&store, key).await;
    }

    let (outcome, errors) =
        common::exact_key_cleanup::run_with_exact_key_cleanup(&store, &owned, async { Ok(()) })
            .await;
    assert!(outcome.is_ok_and(|result| result.is_ok()));
    assert!(errors.is_empty());
    for key in &owned {
        assert!(!exists(&store, key).await);
    }
    assert!(exists(&store, &sentinel).await);
}

#[tokio::test]
async fn test_cancelled_create_from_second_fixture_does_not_claim_first_fixture_object() {
    use qubit_fs_s3_contract::S3ContractConfig;

    let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
    let config = S3ContractConfig {
        endpoint: "memory://".into(),
        bucket: "contract".into(),
        region: "local".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "shared".into(),
        allow_http: false,
    };
    let first = common::Fixture::new(config.clone(), Arc::clone(&store));
    let second = common::Fixture::new(config, Arc::clone(&store));
    let key = Path::from("shared/key");

    let first_request = first.control.begin_create(key.to_string());
    store
        .put_opts(
            &key,
            Bytes::from_static(b"first fixture").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                attributes: first.control.create_attributes(first_request),
                ..Default::default()
            },
        )
        .await
        .expect("first fixture creates shared key");
    first.control.record_created(first_request);

    // This pending request models a second fixture canceled before its
    // create-only rejection is observed. Teardown must not mistake the first
    // fixture's matching key for evidence owned by this request.
    let _second_request = second.control.begin_create(key.to_string());
    let teardown = second.teardown().await;
    assert!(
        teardown.is_err(),
        "unresolved rejected create remains reported"
    );
    assert!(
        second.delete_attempts().is_empty(),
        "second fixture must not delete the key"
    );
    assert!(
        exists(store.as_ref(), &key).await,
        "first fixture's object must remain"
    );

    first
        .teardown()
        .await
        .expect("first fixture owns its object");
    assert!(
        !exists(store.as_ref(), &key).await,
        "first fixture can clean up its own object"
    );
}

#[tokio::test]
async fn test_verification_error_and_not_found_still_clean_all_exact_keys() {
    let store = Arc::new(InMemory::new());
    let owned = [
        Path::from("owned/fail-delete"),
        Path::from("owned/present"),
        Path::from("owned/already-gone"),
    ];
    let sentinel = Path::from("unrelated/sentinel");
    put(&store, &owned[0]).await;
    put(&store, &owned[1]).await;
    put(&store, &sentinel).await;

    let absent = owned[2].clone();
    let failing = owned[0].clone();
    let store_for_delete = Arc::clone(&store);
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_using(
        &owned,
        async { Err(Box::new(io::Error::other("verification marker")) as Box<dyn Error>) },
        |key| {
            let absent = absent.clone();
            let failing = failing.clone();
            let store = Arc::clone(&store_for_delete);
            async move {
                if key == failing {
                    return Err(object_store::Error::Generic {
                        store: "test",
                        source: Box::new(io::Error::other("injected delete failure")),
                    });
                }
                if key == absent {
                    return Err(object_store::Error::NotFound {
                        path: key.to_string(),
                        source: Box::new(io::Error::new(io::ErrorKind::NotFound, "already absent")),
                    });
                }
                store.delete(&key).await
            }
        },
    )
    .await;
    assert!(outcome.as_ref().is_ok_and(|result| {
        result
            .as_ref()
            .is_err_and(|error| error.to_string() == "verification marker")
    }));
    assert_eq!(errors.len(), 1);
    assert!(exists(&store, &owned[0]).await);
    assert!(!exists(&store, &owned[1]).await);
    assert!(exists(&store, &sentinel).await);

    let panic = panic::AssertUnwindSafe(async {
        common::exact_key_cleanup::finalize_verification(outcome, errors);
    })
    .catch_unwind()
    .await
    .expect_err("verification error must remain a failure");
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(message.contains("verification marker"));
    assert!(message.contains("owned/fail-delete"));
    assert!(message.contains("injected delete failure"));
}

#[tokio::test]
async fn test_panic_is_resumed_after_cleanup_and_failed_delete_does_not_stop_loop() {
    let base = Arc::new(InMemory::new());
    let failing = Path::from("owned/fail-delete");
    let remaining = Path::from("owned/delete-me");
    let sentinel = Path::from("unrelated/sentinel");
    for key in [&failing, &remaining, &sentinel] {
        put(base.as_ref(), key).await;
    }
    let base_for_delete = Arc::clone(&base);
    let failing_for_delete = failing.clone();
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_using(
        &[failing.clone(), remaining.clone()],
        async { panic::panic_any(0xF57u32) },
        move |key| {
            let base = Arc::clone(&base_for_delete);
            let failing = failing_for_delete.clone();
            async move {
                if key == failing {
                    return Err(object_store::Error::Generic {
                        store: "test",
                        source: Box::new(io::Error::other("injected delete failure")),
                    });
                }
                base.delete(&key).await
            }
        },
    )
    .await;
    assert_eq!(errors.len(), 1);
    assert!(exists(base.as_ref(), &failing).await);
    assert!(!exists(base.as_ref(), &remaining).await);
    assert!(exists(base.as_ref(), &sentinel).await);

    let resumed = panic::AssertUnwindSafe(async {
        common::exact_key_cleanup::finalize_verification(outcome, errors);
    })
    .catch_unwind()
    .await
    .expect_err("original verification panic must resume");
    assert_eq!(resumed.downcast_ref::<u32>(), Some(&0xF57));
}

#[tokio::test]
async fn test_successful_verification_with_cleanup_failure_fails() {
    let base = Arc::new(InMemory::new());
    let failing = Path::from("owned/fail-delete");
    put(base.as_ref(), &failing).await;
    let failing_for_delete = failing.clone();
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_using(
        &[Path::from("owned/fail-delete")],
        async { Ok(()) },
        move |key| {
            let base = Arc::clone(&base);
            let failing = failing_for_delete.clone();
            async move {
                if key == failing {
                    return Err(object_store::Error::Generic {
                        store: "test",
                        source: Box::new(io::Error::other("injected delete failure")),
                    });
                }
                base.delete(&key).await
            }
        },
    )
    .await;
    assert_eq!(errors.len(), 1);
    let panic = panic::AssertUnwindSafe(async {
        common::exact_key_cleanup::finalize_verification(outcome, errors);
    })
    .catch_unwind()
    .await
    .expect_err("cleanup failure must fail successful verification");
    assert!(
        panic
            .downcast_ref::<String>()
            .unwrap()
            .contains("owned/fail-delete")
    );
}

#[tokio::test]
async fn test_delete_panic_is_reported_and_later_keys_are_still_cleaned() {
    let base = Arc::new(InMemory::new());
    let panic_key = Path::from("owned/panics");
    let later_key = Path::from("owned/later");
    put(base.as_ref(), &panic_key).await;
    put(base.as_ref(), &later_key).await;
    let base_for_delete = Arc::clone(&base);
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_using(
        &[panic_key.clone(), later_key.clone()],
        async { Ok(()) },
        move |key| {
            let base = Arc::clone(&base_for_delete);
            async move {
                if key == Path::from("owned/panics") {
                    panic!("injected delete panic");
                }
                base.delete(&key).await
            }
        },
    )
    .await;
    assert!(outcome.is_ok_and(|result| result.is_ok()));
    assert_eq!(errors.len(), 1);
    assert!(errors[0].contains("owned/panics"));
    assert!(errors[0].contains("injected delete panic"));
    assert!(exists(base.as_ref(), &panic_key).await);
    assert!(!exists(base.as_ref(), &later_key).await);
}

#[tokio::test]
async fn test_cleanup_retry_does_not_reclaim_a_key_recreated_after_success() {
    use std::collections::HashSet;
    use std::sync::Mutex;

    let store = Arc::new(InMemory::new());
    let cleaned = Path::from("owned/cleaned");
    let retry = Path::from("owned/retry");
    let ledger = Arc::new(Mutex::new(HashSet::from([cleaned.clone(), retry.clone()])));
    put(store.as_ref(), &cleaned).await;
    put(store.as_ref(), &retry).await;
    let retry_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let store_for_delete = Arc::clone(&store);
    let retry_for_delete = retry.clone();
    let retry_once_for_delete = Arc::clone(&retry_once);
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_ledger_using(
        Arc::clone(&ledger),
        async { Ok(()) },
        move |key| {
            let store = Arc::clone(&store_for_delete);
            let retry = retry_for_delete.clone();
            let fail = Arc::clone(&retry_once_for_delete);
            async move {
                if key == retry && fail.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    return Err(object_store::Error::Generic {
                        store: "test",
                        source: Box::new(io::Error::other("retry later")),
                    });
                }
                store.delete(&key).await
            }
        },
    )
    .await;
    assert!(outcome.is_ok_and(|result| result.is_ok()));
    assert_eq!(errors.len(), 1);
    put(store.as_ref(), &cleaned).await;
    let store_for_delete = Arc::clone(&store);
    let (outcome, errors) = common::exact_key_cleanup::run_with_exact_key_cleanup_ledger_using(
        Arc::clone(&ledger),
        async { Ok(()) },
        move |key| {
            let store = Arc::clone(&store_for_delete);
            async move { store.delete(&key).await }
        },
    )
    .await;
    assert!(outcome.is_ok_and(|result| result.is_ok()));
    assert!(errors.is_empty());
    assert!(
        exists(store.as_ref(), &cleaned).await,
        "retry must leave a replacement at an already-cleaned key"
    );
    assert!(
        !exists(store.as_ref(), &retry).await,
        "the unresolved key must be retried"
    );
}

#[tokio::test]
async fn test_real_fixture_teardown_retries_only_definitely_unsent_delete() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("teardown-retry");
    let cleaned = Path::from("teardown-retry/cleaned");
    let retry = Path::from("teardown-retry/retry");
    for name in ["cleaned", "retry"] {
        let mut write = fixture
            .filesystem
            .begin_write_all(
                qubit_fs::Path::parse_literal(name).unwrap(),
                b"owned".to_vec(),
                WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
            )
            .unwrap();
        write.execute().await.unwrap();
    }
    fixture.fail_delete_once(retry.clone());

    let first = fixture
        .teardown()
        .await
        .expect_err("injected deletion must be reported");
    assert!(first.to_string().contains("delete teardown-retry/retry"));
    assert!(
        first
            .to_string()
            .contains("injected exact-key delete failure")
    );
    let source = std::error::Error::source(&first).expect("aggregate cleanup source");
    let sdk_source = std::error::Error::source(source).expect("original SDK error source");
    assert!(
        sdk_source
            .to_string()
            .contains("injected exact-key delete failure")
    );
    assert!(!exists(&fixture.store, &cleaned).await);
    assert!(exists(&fixture.store, &retry).await);

    fixture
        .store
        .put_opts(
            &cleaned,
            Bytes::from_static(b"replacement").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    fixture
        .teardown()
        .await
        .expect("known unsent deletion retries");

    let attempts = fixture.delete_attempts();
    assert_eq!(attempts.len(), 3);
    assert_eq!(
        attempts[..2]
            .iter()
            .cloned()
            .collect::<std::collections::HashSet<_>>(),
        std::collections::HashSet::from([cleaned.clone(), retry.clone()])
    );
    assert_eq!(attempts[2], retry, "only the definitely unsent key retries");
    assert_eq!(attempts.iter().filter(|key| **key == cleaned).count(), 1);
    assert_eq!(attempts.iter().filter(|key| **key == retry).count(), 2);
    assert_eq!(
        fixture
            .store
            .get(&cleaned)
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        b"replacement"
    );
    assert!(!exists(&fixture.store, &retry).await);
}

#[tokio::test]
async fn test_ambiguous_delete_response_does_not_delete_same_key_replacement() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("ambiguous-delete");
    let ambiguous = Path::from("ambiguous-delete/key");
    let mut write = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("key").unwrap(),
            b"owned".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    write.execute().await.unwrap();
    fixture.fail_delete_response_once(ambiguous.clone());

    let first = fixture
        .teardown()
        .await
        .expect_err("ambiguous SDK response must be reported");
    assert!(
        first
            .to_string()
            .contains("ambiguous exact-key delete response failure")
    );
    assert!(!exists(&fixture.store, &ambiguous).await);

    fixture
        .store
        .put_opts(
            &ambiguous,
            Bytes::from_static(b"replacement").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    fixture
        .teardown()
        .await
        .expect("HEAD confirms the old marker is absent after the completed DELETE");

    assert_eq!(fixture.delete_attempts(), vec![ambiguous.clone()]);
    assert_eq!(
        fixture
            .store
            .get(&ambiguous)
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        b"replacement"
    );
}

#[tokio::test]
async fn test_ambiguous_delete_head_settles_missing_object_without_retry() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("ambiguous-delete-missing");
    let key = Path::from("ambiguous-delete-missing/key");
    let mut write = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("key").unwrap(),
            b"owned".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    write.execute().await.unwrap();
    fixture.fail_delete_response_once(key.clone());

    let first = fixture
        .teardown()
        .await
        .expect_err("the lost response must be reported initially");
    assert!(
        first
            .to_string()
            .contains("injected ambiguous exact-key delete response failure")
    );
    assert!(!exists(&fixture.store, &key).await);
    fixture
        .teardown()
        .await
        .expect("independent HEAD confirms the completed delete removed the old object");
    assert_eq!(fixture.delete_attempts(), vec![key]);
}

#[tokio::test]
async fn test_ambiguous_delete_keeps_original_source_when_old_marker_remains() {
    use object_store::Attribute;
    use object_store::GetOptions;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("ambiguous-delete-old-object");
    let key = Path::from("ambiguous-delete-old-object/key");
    let mut write = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("key").unwrap(),
            b"owned".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    write.execute().await.unwrap();
    let original = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let marker = original
        .attributes
        .get(&Attribute::Metadata("qubit-fixture-create-id".into()))
        .expect("owned marker")
        .to_string();
    fixture.fail_delete_response_once(key.clone());

    let first = fixture
        .teardown()
        .await
        .expect_err("the ambiguous response must be reported");
    assert!(
        first
            .to_string()
            .contains("injected ambiguous exact-key delete response failure")
    );
    fixture
        .store
        .put_opts(
            &key,
            Bytes::from_static(b"old object still present").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Overwrite,
                attributes: [(
                    Attribute::Metadata("qubit-fixture-create-id".into()),
                    marker,
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let pending = fixture
        .teardown()
        .await
        .expect_err("a matching old marker must remain unresolved without retry");
    assert!(
        pending
            .to_string()
            .contains("ambiguous-delete-old-object/key")
    );
    assert!(
        pending
            .to_string()
            .contains("injected ambiguous exact-key delete response failure")
    );
    let aggregate = std::error::Error::source(&pending)
        .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
        .expect("cleanup failure aggregate");
    assert!(aggregate.sources().any(|source| {
        source
            .to_string()
            .contains("injected ambiguous exact-key delete response failure")
    }));
    assert_eq!(fixture.delete_attempts(), vec![key.clone()]);
    assert!(exists(&fixture.store, &key).await);
}

#[tokio::test]
async fn test_fixture_teardown_aggregates_pending_create_and_delete_failures() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("aggregate-cleanup");
    let failed = Path::from("aggregate-cleanup/fail");
    let failed_again = Path::from("aggregate-cleanup/fail-again");
    let normal = Path::from("aggregate-cleanup/normal");
    for name in ["fail", "fail-again", "normal"] {
        let mut write = fixture
            .filesystem
            .begin_write_all(
                qubit_fs::Path::parse_literal(name).unwrap(),
                b"owned".to_vec(),
                WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
            )
            .unwrap();
        write.execute().await.unwrap();
    }
    let request_id = fixture
        .control
        .begin_create("aggregate-cleanup/unresolved".into());
    fixture.fail_delete_once(failed.clone());
    fixture.fail_delete_once(failed_again.clone());

    let error = fixture
        .teardown()
        .await
        .expect_err("both cleanup failures must be reported");
    assert!(
        error
            .to_string()
            .contains("resolve create ownership (object missing) aggregate-cleanup/unresolved")
    );
    assert!(error.to_string().contains("delete aggregate-cleanup/fail"));
    assert!(
        error
            .to_string()
            .contains("delete aggregate-cleanup/fail-again")
    );
    assert!(
        error
            .to_string()
            .contains("injected exact-key delete failure")
    );
    let aggregate = std::error::Error::source(&error)
        .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
        .expect("cleanup aggregate source type");
    let sources = aggregate.sources().collect::<Vec<_>>();
    assert_eq!(
        sources.len(),
        3,
        "missing-object and both delete SDK errors remain inspectable"
    );
    assert!(
        sources
            .iter()
            .filter(|source| {
                source
                    .to_string()
                    .contains("injected exact-key delete failure")
            })
            .count()
            == 2
    );
    assert!(
        sources
            .iter()
            .any(|source| source.to_string().contains("aggregate-cleanup/unresolved"))
    );
    assert!(exists(&fixture.store, &failed).await);
    assert!(exists(&fixture.store, &failed_again).await);
    assert!(!exists(&fixture.store, &normal).await);
    assert_eq!(
        fixture.delete_attempts().len(),
        3,
        "normal owned key is still attempted"
    );

    fixture.control.reject_create(request_id);
    fixture
        .teardown()
        .await
        .expect("known unsent deletions retry after ownership resolution");
    assert_eq!(fixture.delete_attempts().len(), 5);
    assert!(!exists(&fixture.store, &failed).await);
    assert!(!exists(&fixture.store, &failed_again).await);
}

#[tokio::test]
async fn test_fixture_teardown_retains_object_when_create_marker_is_missing_or_mismatched() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    for (prefix, marker) in [
        ("missing-marker", None),
        ("mismatched-marker", Some("other")),
    ] {
        let fixture = common::Fixture::memory(prefix);
        let key = Path::from(format!("{prefix}/key"));
        let mut write = fixture
            .filesystem
            .begin_write_all(
                qubit_fs::Path::parse_literal("key").unwrap(),
                b"original".to_vec(),
                WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
            )
            .unwrap();
        write.execute().await.unwrap();

        let attributes = marker
            .map(|marker| {
                [(
                    object_store::Attribute::Metadata("qubit-fixture-create-id".into()),
                    marker,
                )]
                .into_iter()
                .collect()
            })
            .unwrap_or_default();
        fixture
            .store
            .put_opts(
                &key,
                Bytes::from_static(b"replacement").into(),
                object_store::PutOptions {
                    mode: object_store::PutMode::Overwrite,
                    attributes,
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        let error = fixture
            .teardown()
            .await
            .expect_err("unverified ownership must retain the object");
        assert!(error.to_string().contains("verify create ownership"));
        assert_eq!(fixture.delete_attempts().len(), 0);
        assert_eq!(
            fixture
                .store
                .get(&key)
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
                .as_ref(),
            b"replacement"
        );
    }
}

#[tokio::test]
async fn test_teardown_reconciles_head_proven_pending_create_once() {
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("pending-create-reconciled");
    let key = Path::from("pending-create-reconciled/key");
    let request_id = fixture.control.begin_create(key.to_string());
    fixture
        .store
        .put_opts(
            &key,
            Bytes::from_static(b"committed pending create").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                attributes: fixture.control.create_attributes(request_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    fixture.path("key").unwrap();

    fixture
        .teardown()
        .await
        .expect("HEAD proves this request owns the key");
    fixture
        .teardown()
        .await
        .expect("reconciled create is not enqueued again");
    assert_eq!(fixture.delete_attempts(), vec![key.clone()]);
    assert!(!exists(&fixture.store, &key).await);
}

#[tokio::test]
async fn test_pending_create_missing_and_marker_mismatch_are_distinct_and_remain_pending() {
    use qubit_fs_testkit::AsyncFileSystemFixture;

    for (prefix, has_object, expected_operation) in [
        (
            "pending-create-missing",
            false,
            "resolve create ownership (object missing)",
        ),
        (
            "pending-create-mismatch",
            true,
            "resolve create ownership (marker mismatch)",
        ),
    ] {
        let fixture = common::Fixture::memory(prefix);
        let key = Path::from(format!("{prefix}/key"));
        let request_id = fixture.control.begin_create(key.to_string());
        if has_object {
            fixture
                .store
                .put_opts(
                    &key,
                    Bytes::from_static(b"unowned replacement").into(),
                    object_store::PutOptions {
                        mode: object_store::PutMode::Create,
                        attributes: [(
                            object_store::Attribute::Metadata("qubit-fixture-create-id".into()),
                            format!("{}-other", fixture.control.create_marker(request_id)),
                        )]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }

        let error = fixture
            .teardown()
            .await
            .expect_err("unproven ownership remains pending");
        assert!(error.to_string().contains(expected_operation), "{error}");
        assert_eq!(fixture.control.pending_create_keys(), vec![key.to_string()]);
        assert!(fixture.delete_attempts().is_empty());
        if has_object {
            assert!(
                exists(&fixture.store, &key).await,
                "marker mismatch must retain replacement"
            );
        } else {
            let aggregate = std::error::Error::source(&error)
                .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
                .expect("cleanup source aggregate");
            assert_eq!(
                aggregate.sources().count(),
                1,
                "NotFound source is preserved"
            );
        }
    }
}

#[tokio::test]
async fn test_if_match_does_not_reapply_confirmed_marker_to_same_etag_external_object() {
    use object_store::Attribute;
    use object_store::GetOptions;
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("confirmed-marker-replaced");
    let path = qubit_fs::Path::parse_literal("key").unwrap();
    let key = Path::from("confirmed-marker-replaced/key");
    let mut create = fixture
        .filesystem
        .begin_write_all(
            path.clone(),
            b"fixture-created".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    create.execute().await.unwrap();
    assert!(fixture.control.created_keys().contains(&key.to_string()));

    fixture
        .store
        .put_opts(
            &key,
            Bytes::from_static(b"external replacement").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Overwrite,
                attributes: [(
                    Attribute::Metadata("qubit-fixture-create-id".into()),
                    "external-marker",
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let observed = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let etag = observed.meta.e_tag.expect("external object ETag");
    let mut update = fixture
        .filesystem
        .begin_write_all(
            path,
            b"conditional update".to_vec(),
            WriteOptions::default()
                .with_disposition(WriteDisposition::CreateOrReplace)
                .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new(etag))),
        )
        .unwrap();
    update.execute().await.expect("matching ETag update");

    let updated = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(
        updated
            .attributes
            .get(&Attribute::Metadata("qubit-fixture-create-id".into()))
            .is_none(),
        "the confirmed marker does not transfer to an object with a different observed marker"
    );
    let error = fixture
        .teardown()
        .await
        .expect_err("replacement no longer proves fixture ownership");
    assert!(error.to_string().contains("verify create ownership"));
    assert!(fixture.delete_attempts().is_empty());
    assert!(exists(&fixture.store, &key).await);
}

#[tokio::test]
async fn test_if_match_does_not_reapply_arbitrary_marker_from_pending_key() {
    use object_store::Attribute;
    use object_store::GetOptions;
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("pending-marker-replaced");
    let path = qubit_fs::Path::parse_literal("key").unwrap();
    let key = Path::from("pending-marker-replaced/key");
    fixture.control.begin_create(key.to_string());
    fixture
        .store
        .put_opts(
            &key,
            Bytes::from_static(b"external object").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                attributes: [(
                    Attribute::Metadata("qubit-fixture-create-id".into()),
                    "arbitrary-marker",
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let observed = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let etag = observed.meta.e_tag.expect("external object ETag");
    let mut update = fixture
        .filesystem
        .begin_write_all(
            path,
            b"conditional update".to_vec(),
            WriteOptions::default()
                .with_disposition(WriteDisposition::CreateOrReplace)
                .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new(etag))),
        )
        .unwrap();
    update.execute().await.expect("matching ETag update");

    let updated = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(
        updated
            .attributes
            .get(&Attribute::Metadata("qubit-fixture-create-id".into()))
            .is_none(),
        "a pending key alone does not prove an arbitrary marker"
    );
    assert!(
        fixture
            .control
            .pending_create_keys()
            .contains(&key.to_string())
    );
    let error = fixture
        .teardown()
        .await
        .expect_err("unproven pending create remains unresolved");
    assert!(error.to_string().contains("marker mismatch"));
    assert!(fixture.delete_attempts().is_empty());
    assert!(exists(&fixture.store, &key).await);
}

#[tokio::test]
async fn test_if_match_reads_pending_create_marker_and_keeps_other_object_unowned() {
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("pending-update");
    let key = Path::from("pending-update/key");
    let pending_id = fixture.control.begin_create(key.to_string());
    fixture
        .store
        .put_opts(
            &key,
            Bytes::from_static(b"before").into(),
            object_store::PutOptions {
                mode: object_store::PutMode::Create,
                attributes: fixture.control.create_attributes(pending_id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let etag = fixture.store.head(&key).await.unwrap().e_tag.unwrap();
    let mut update = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("key").unwrap(),
            b"after".to_vec(),
            WriteOptions::default()
                .with_disposition(WriteDisposition::CreateOrReplace)
                .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new(
                    etag.clone(),
                ))),
        )
        .unwrap();
    update.execute().await.expect("matching ETag update");
    assert_eq!(fixture.control.put_calls(), 1);

    let other_key = Path::from("pending-update/other");
    fixture.path("other").unwrap();
    fixture
        .store
        .put(&other_key, Bytes::from_static(b"unowned").into())
        .await
        .unwrap();
    let mut wrong_etag = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("other").unwrap(),
            b"must not replace".to_vec(),
            WriteOptions::default()
                .with_disposition(WriteDisposition::CreateOrReplace)
                .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new(
                    "wrong-etag",
                ))),
        )
        .unwrap();
    assert!(wrong_etag.execute().await.is_err());
    assert_eq!(
        fixture.control.put_calls(),
        2,
        "conditional PUT was committed to SDK"
    );
    assert!(fixture.store.head(&other_key).await.is_ok());

    fixture
        .teardown()
        .await
        .expect("pending object marker remains owned");
    assert_eq!(fixture.delete_attempts(), vec![key.clone()]);
    assert!(exists(&fixture.store, &other_key).await);
}

#[tokio::test]
async fn test_if_match_confirmed_owned_object_retains_marker_for_exact_teardown() {
    use object_store::Attribute;
    use object_store::GetOptions;
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("confirmed-if-match-cleanup");
    let path = qubit_fs::Path::parse_literal("owned").unwrap();
    let key = Path::from("confirmed-if-match-cleanup/owned");
    let mut create = fixture
        .filesystem
        .begin_write_all(
            path.clone(),
            b"before update".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    create.execute().await.unwrap();
    assert!(fixture.control.created_keys().contains(&key.to_string()));

    let original = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let etag = original.meta.e_tag.expect("confirmed object ETag");
    let marker = original
        .attributes
        .get(&Attribute::Metadata("qubit-fixture-create-id".into()))
        .expect("confirmed create marker")
        .as_ref()
        .to_owned();
    let mut update = fixture
        .filesystem
        .begin_write_all(
            path,
            b"after update".to_vec(),
            WriteOptions::default()
                .with_disposition(WriteDisposition::CreateOrReplace)
                .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new(etag))),
        )
        .unwrap();
    update
        .execute()
        .await
        .expect("confirmed-owned IfMatch update");

    let updated = fixture.store.get(&key).await.unwrap();
    assert_eq!(updated.bytes().await.unwrap().as_ref(), b"after update");
    let updated_head = fixture
        .store
        .get_opts(
            &key,
            GetOptions {
                head: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated_head
            .attributes
            .get(&Attribute::Metadata("qubit-fixture-create-id".into()))
            .map(|value| value.as_ref()),
        Some(marker.as_str()),
        "a valid confirmed marker survives the conditional replacement"
    );

    let unrelated = Path::from("confirmed-if-match-cleanup/unrelated");
    fixture.path("unrelated").unwrap();
    fixture
        .store
        .put(&unrelated, Bytes::from_static(b"sentinel").into())
        .await
        .unwrap();

    fixture
        .teardown()
        .await
        .expect("confirmed marker still proves exact-key ownership");
    assert_eq!(fixture.delete_attempts(), vec![key.clone()]);
    assert!(!exists(&fixture.store, &key).await);
    assert!(exists(&fixture.store, &unrelated).await);
}

#[tokio::test]
async fn test_dropped_teardown_future_keeps_delete_outcome_unresolved() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let fixture = common::Fixture::memory("dropped-delete");
    let key = Path::from("dropped-delete/key");
    let mut write = fixture
        .filesystem
        .begin_write_all(
            qubit_fs::Path::parse_literal("key").unwrap(),
            b"owned".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    write.execute().await.unwrap();
    fixture.hold_delete_response_once();

    let mut teardown = Box::pin(fixture.teardown());
    tokio::select! {
        result = &mut teardown => panic!("teardown settled before the held delete response: {result:?}"),
        () = fixture.wait_for_delete_response() => {},
    }
    drop(teardown);
    assert!(!exists(&fixture.store, &key).await);

    let error = fixture
        .teardown()
        .await
        .expect_err("a dropped teardown must retain unresolved deletion evidence");
    assert!(
        error
            .to_string()
            .contains("delete outcome unresolved after cancellation")
    );
    assert_eq!(fixture.delete_attempts(), vec![key.clone()]);
    assert!(!exists(&fixture.store, &key).await);
}

#[tokio::test]
async fn test_sdk_delete_error_preserves_object_source_and_does_not_retry_delete() {
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let (observations_tx, observations_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut object_present = false;
        let mut marker = String::new();
        let mut delete_count = 0;
        let mut head_count = 0;
        for _ in 0..4 {
            let (mut socket, _) = listener.accept().await.expect("SDK request");
            let (request, body) = read_http_request(&mut socket).await;
            if request.starts_with("put ") {
                marker = marker_from_put(&request);
                object_present = true;
                respond(&mut socket, b"HTTP/1.1 200 OK\r\nETag: \"owned\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            } else if request.starts_with("head ") {
                assert!(object_present, "independent HEAD observes the old object");
                head_count += 1;
                respond_owned_head(&mut socket, &marker).await;
            } else if request.starts_with("post ") && request.contains("?delete") {
                assert!(
                    body.contains("<Key>sdk-delete-error/key</Key>"),
                    "DELETE body: {body}"
                );
                assert!(
                    object_present,
                    "failed DELETE leaves the old object present"
                );
                delete_count += 1;
                respond(&mut socket, b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            } else {
                panic!("unexpected SDK request: {request}");
            }
        }
        observations_tx
            .send((head_count, delete_count, object_present))
            .expect("scenario receives server observations");
    });

    let config = local_s3_config(address, "sdk-delete-error");
    let fixture = common::Fixture::new(config.clone(), local_s3_store(&config));
    assert!(matches!(
        fixture
            .seed_file("key", b"owned")
            .await
            .expect("seed object through SDK"),
        qubit_fs_testkit::FixtureSupport::Supported(_)
    ));

    common::http_support::run_http_scenario(
        "SDK DELETE failure with old object retained",
        server,
        || {},
        async move {
            let first = fixture
                .teardown()
                .await
                .expect_err("SDK DELETE 503 must fail teardown");
            assert!(first.to_string().contains("delete sdk-delete-error/key"));
            let first_sources = std::error::Error::source(&first)
                .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
                .expect("first cleanup failure aggregate")
                .sources()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            assert_eq!(first_sources.len(), 1);
            assert!(first_sources[0].contains("503"), "{}", first_sources[0]);
            assert_eq!(fixture.delete_attempts().len(), 1);

            let retry = fixture
                .teardown()
                .await
                .expect_err("an unresolved DELETE must remain pending");
            assert!(retry.to_string().contains("delete outcome unresolved"));
            let retry_sources = std::error::Error::source(&retry)
                .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
                .expect("retry cleanup failure aggregate")
                .sources()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            assert_eq!(retry_sources.len(), 1);
            assert!(retry_sources[0].contains("503"), "{}", retry_sources[0]);
            assert_eq!(
                fixture.delete_attempts().len(),
                1,
                "retry cannot repeat DELETE"
            );
            let (head_count, delete_count, object_present) = observations_rx
                .await
                .map_err(|error| format!("mock server observations missing: {error}"))?;
            assert_eq!(head_count, 2, "ownership and retry use independent HEADs");
            assert_eq!(delete_count, 1);
            assert!(
                object_present,
                "failed SDK DELETE leaves old object present"
            );
            Ok(())
        },
    )
    .await
    .expect("SDK DELETE failure is retained without a second request");
}

#[tokio::test]
async fn test_cancelled_sdk_delete_is_observed_without_resending_request() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let (delete_seen_tx, delete_seen_rx) = tokio::sync::oneshot::channel();
    let mut delete_seen_tx = Some(delete_seen_tx);
    let (observations_tx, observations_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut object_present = false;
        let mut marker = String::new();
        let mut delete_count = 0;
        let mut head_count = 0;
        loop {
            let (mut socket, _) = listener.accept().await.expect("SDK request");
            let (request, body) = read_http_request(&mut socket).await;
            if request.starts_with("put ") {
                marker = marker_from_put(&request);
                object_present = true;
                respond(&mut socket, b"HTTP/1.1 200 OK\r\nETag: \"owned\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            } else if request.starts_with("head ") {
                assert!(object_present, "independent HEAD sees the unchanged object");
                head_count += 1;
                respond_owned_head(&mut socket, &marker).await;
                if delete_count == 0 {
                    continue;
                }
                break;
            } else if request.starts_with("post ") && request.contains("?delete") {
                assert!(
                    body.contains("<Key>sdk-delete-cancel/key</Key>"),
                    "DELETE body: {body}"
                );
                delete_count += 1;
                delete_seen_tx
                    .take()
                    .expect("only one DELETE request")
                    .send(())
                    .expect("test awaits confirmed DELETE request");
                // The remote object remains present and the response is withheld.
                // Dropping teardown cancels only the client future.
            } else {
                panic!("unexpected SDK request: {request}");
            }
        }
        observations_tx
            .send((head_count, delete_count, object_present))
            .expect("scenario receives server observations");
    });

    let config = local_s3_config(address, "sdk-delete-cancel");
    let fixture = common::Fixture::new(config.clone(), local_s3_store(&config));
    assert!(matches!(
        fixture
            .seed_file("key", b"owned")
            .await
            .expect("seed object through SDK"),
        qubit_fs_testkit::FixtureSupport::Supported(_)
    ));

    common::http_support::run_http_scenario(
        "cancelled SDK DELETE request",
        server,
        || {},
        async move {
            let mut teardown = Box::pin(fixture.teardown());
            tokio::select! {
                result = &mut teardown => return Err(format!("teardown completed before DELETE response: {result:?}")),
                seen = delete_seen_rx => seen.map_err(|error| format!("DELETE request was not observed: {error}"))?,
            }
            drop(teardown);

            let error = fixture
                .teardown()
                .await
                .expect_err("cancellation must retain unresolved delete state");
            assert!(error.to_string().contains("delete outcome unresolved after cancellation"));
            assert_eq!(fixture.delete_attempts().len(), 1, "cancelled DELETE cannot be resent");
            let (head_count, delete_count, object_present) = observations_rx
                .await
                .map_err(|error| format!("mock server observations missing: {error}"))?;
            assert_eq!(head_count, 2, "ownership check and cancellation observation");
            assert_eq!(delete_count, 1);
            assert!(object_present, "withheld response leaves the mock object present");
            Ok(())
        },
    )
    .await
    .expect("cancelled SDK DELETE is observed and never repeated");
}
