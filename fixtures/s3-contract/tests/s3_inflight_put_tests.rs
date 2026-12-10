// =============================================================================
//    Copyright (c) 2025 - 2026 Haixing Hu.
//
//    SPDX-License-Identifier: Apache-2.0
//
//    Licensed under the Apache License, Version 2.0.
// =============================================================================
//! Deterministic local HTTP boundary evidence for a PUT awaiting its response.

use std::sync::Arc;

use object_store::ObjectStore;
use object_store::ObjectStoreExt;
use qubit_fs::Path;
use qubit_fs::write::AsyncWriterRecovery;
use qubit_fs::write::WriteAbortOutcome;
use qubit_fs::write::WriteDisposition;
use qubit_fs::write::WriteFailureState;
use qubit_fs::write::WriteOptions;
use qubit_fs_s3_contract::S3ContractConfig;
use qubit_fs_s3_contract::TestControl;
use qubit_fs_s3_contract::TestStage;
use qubit_fs_s3_contract::open_with_control;
use qubit_fs_testkit::AsyncFileSystemFixture;
mod common;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

/// Cancellation after the HTTP request was received cannot prove NotPublished.
#[tokio::test]
async fn test_cancelled_inflight_put_remains_indeterminate_during_abort() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("address");
    let (received_tx, received_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("connection");
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let count = socket.read(&mut chunk).await.expect("request read");
            assert!(count > 0, "request ended before headers and body");
            request.extend_from_slice(&chunk[..count]);
            if let Some(boundary) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..boundary]).to_ascii_lowercase();
                assert!(headers.contains("x-amz-meta-qubit-fixture-create-id:"), "{headers}");
                let length: usize = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .expect("content length")
                    .trim()
                    .parse()
                    .expect("numeric length");
                if request.len() >= boundary + 4 + length {
                    break;
                }
            }
        }
        received_tx.send(()).expect("request acknowledgement");
        release_rx.await.expect("explicit response release");
        // Cancellation may close the connection. Neither outcome is publication
        // evidence.
        let _response = socket
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"stored\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
    });
    let config = S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "inflight".into(),
        allow_http: true,
    };
    let store: Arc<dyn ObjectStore> = Arc::new(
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
            .expect("mock SDK client"),
    );
    let control = TestControl::default();
    let fs = open_with_control(config, store, control.clone()).expect("facade");
    let mut operation = fs
        .begin_write_all(
            Path::parse_literal("key").expect("path"),
            b"payload".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .expect("operation");
    common::http_support::run_http_scenario(
        "inflight PUT ACK / response",
        server,
        move || {
            let _ = release_tx.send(());
        },
        async move {
            let mut execute = Box::pin(operation.execute());
            tokio::select! {
                result = &mut execute => panic!("operation completed before held HTTP response: {result:?}"),
                received = received_rx => received.expect("server received request"),
            }
            drop(execute);
            assert_eq!(operation.written_bytes(), 7);
            let Some(AsyncWriterRecovery::Opened(mut writer)) = operation.take_recovery() else {
                panic!("retained session")
            };
            assert_eq!(
                writer.abort_async().await.expect("abort observation"),
                WriteAbortOutcome::Indeterminate
            );
            let failure = operation.execute().await.expect_err("no repeated execution");
            assert_eq!(failure.state(), WriteFailureState::Indeterminate);
            assert_eq!(control.put_calls(), 1);
            Ok(())
        },
    )
    .await
    .expect("inflight PUT completed and server was joined");
}

#[tokio::test]
async fn test_fixture_teardown_recovers_committed_put_after_response_is_lost() {
    use qubit_fs::write::AsyncWriterRecovery;
    use qubit_fs::write::WriteAbortOutcome;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let (put_seen_tx, put_seen_rx) = tokio::sync::oneshot::channel();
    let (server_result_tx, server_result_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut put_socket, _) = listener.accept().await.expect("PUT connection");
        let (put_headers, _) = read_complete_http_request(&mut put_socket).await;
        assert!(put_headers.starts_with("put "), "{put_headers}");
        let marker = put_headers
            .lines()
            .find_map(|line| line.strip_prefix("x-amz-meta-qubit-fixture-create-id:"))
            .expect("create marker header")
            .trim()
            .to_owned();
        // The backend commits the object, then withholds the PUT response.
        put_seen_tx.send(marker.clone()).expect("PUT observation");

        let mut present = true;
        let mut head_count = 0;
        let mut delete_count = 0;
        while delete_count == 0 {
            let (mut socket, _) = listener.accept().await.expect("teardown request");
            let (request, body) = read_complete_http_request(&mut socket).await;
            if request.starts_with("head ") {
                assert!(present, "HEAD after deletion must not claim the object exists");
                head_count += 1;
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nETag: \"owned\"\r\nLast-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\nx-amz-meta-qubit-fixture-create-id: {marker}\r\nConnection: close\r\n\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("HEAD response");
            } else if request.starts_with("post ") && request.contains("?delete") {
                assert!(present, "teardown may delete only the committed object");
                let body = body.expect("DELETE request body");
                let deleted_keys: Vec<_> = body
                    .split("<Key>")
                    .skip(1)
                    .filter_map(|element| element.split_once("</Key>").map(|(key, _)| key))
                    .collect();
                assert_eq!(deleted_keys, ["committed-inflight/key"]);
                present = false;
                delete_count += 1;
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 129\r\nConnection: close\r\n\r\n<DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Deleted><Key>committed-inflight/key</Key></Deleted></DeleteResult>")
                    .await
                    .expect("DELETE response");
            } else {
                panic!("unexpected teardown request: {request}");
            }
        }
        assert_eq!(head_count, 2, "resolve pending PUT, then recheck ownership");
        assert!(!present);
        // A late acknowledgement cannot reach the dropped SDK future.
        let _ = put_socket
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"owned\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await;
        server_result_tx
            .send((marker, head_count, delete_count, present))
            .expect("scenario receives server assertions");
    });

    let config = S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "committed-inflight".into(),
        allow_http: true,
    };
    let store: Arc<dyn ObjectStore> = Arc::new(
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
    );
    let fixture = common::Fixture::new(config, store);
    let mut operation = fixture
        .filesystem
        .begin_write_all(
            Path::parse_literal("key").expect("logical key"),
            b"payload".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .expect("create operation");
    common::http_support::run_http_scenario("committed inflight PUT fixture teardown", server, || {}, async move {
        let mut execution = Box::pin(operation.execute());
        let request_marker = tokio::select! {
            result = &mut execution => {
                return Err(format!("PUT completed before the delayed response: {result:?}"));
            }
            marker = put_seen_rx => {
                marker.map_err(|error| format!("backend PUT handshake failed: {error}"))?
            }
        };
        drop(execution);
        assert_eq!(fixture.control.pending_create_keys(), vec!["committed-inflight/key"]);

        let Some(AsyncWriterRecovery::Opened(mut writer)) = operation.take_recovery() else {
            return Err("cancelled create remains recoverable".into());
        };
        assert_eq!(
            writer.abort_async().await.expect("abort observation"),
            WriteAbortOutcome::Indeterminate
        );

        fixture
            .teardown()
            .await
            .map_err(|error| format!("fixture teardown failed: {error}"))?;
        assert!(fixture.control.pending_create_keys().is_empty());
        let (stored_marker, head_count, delete_count, present) = server_result_rx
            .await
            .map_err(|error| format!("mock server result missing: {error}"))?;
        assert_eq!(stored_marker, request_marker);
        assert_eq!(head_count, 2);
        assert_eq!(delete_count, 1);
        assert!(!present);
        Ok(())
    })
    .await
    .expect("inflight PUT teardown completed and server assertions passed");
}

#[tokio::test]
async fn test_pending_create_head_failure_preserves_sdk_source_and_never_deletes_unknown_key() {
    use qubit_fs_testkit::AsyncFileSystemFixture;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.expect("pending HEAD");
            let (request, _) = read_complete_http_request(&mut socket).await;
            assert!(request.starts_with("head "), "{request}");
            requests.push(request);
            socket
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("HEAD failure response");
        }
        assert!(
            requests
                .iter()
                .any(|request| request.contains("/head-observation/pending"))
        );
        assert!(
            requests
                .iter()
                .any(|request| request.contains("/head-observation/other"))
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "unknown ownership and injected delete failure must not send DELETE"
        );
    });

    let config = S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "head-observation".into(),
        allow_http: true,
    };
    let store: Arc<dyn ObjectStore> = Arc::new(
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
    );
    let fixture = common::Fixture::new(config, store);
    fixture.control.begin_create("head-observation/pending".into());
    fixture.control.begin_create("head-observation/other".into());

    common::http_support::run_http_scenario("pending create ownership HEAD failure", server, || {}, async move {
        let error = fixture
            .teardown()
            .await
            .expect_err("HEAD failures for both pending keys aggregate");
        assert!(
            error
                .to_string()
                .contains("observe pending create ownership head-observation/pending")
        );
        assert!(
            error
                .to_string()
                .contains("observe pending create ownership head-observation/other")
        );
        let aggregate = std::error::Error::source(&error)
            .and_then(|source| source.downcast_ref::<common::fixture::CleanupFailures>())
            .expect("cleanup failure aggregate");
        let sources = aggregate.sources().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(sources.len(), 2, "both original SDK errors remain inspectable");
        assert!(sources.iter().all(|source| source.contains("503 Service Unavailable")));
        assert_eq!(fixture.control.pending_create_keys().len(), 2);
        assert!(
            fixture.delete_attempts().is_empty(),
            "unknown ownership is never deleted"
        );
        Ok(())
    })
    .await
    .expect("SDK HEAD error retained with no unknown-key DELETE");
}

#[tokio::test]
async fn test_if_match_head_failure_is_not_counted_as_put() {
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteFailureState;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("conditional HEAD");
        let (request, _) = read_complete_http_request(&mut socket).await;
        assert!(request.starts_with("head "), "{request}");
        assert!(
            request.contains("if-match: expected-etag"),
            "conditional HEAD: {request}"
        );
        socket
            .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .expect("HEAD failure response");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "failed ownership HEAD must not dispatch a PUT"
        );
    });
    let config = S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "if-match-head-failure".into(),
        allow_http: true,
    };
    let store: Arc<dyn ObjectStore> = Arc::new(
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
    );
    let control = TestControl::default();
    control.begin_create("if-match-head-failure/key".into());
    let filesystem = open_with_control(config, store, control.clone()).expect("facade");
    common::http_support::run_http_scenario("IfMatch ownership HEAD failure", server, || {}, async move {
        let mut operation = filesystem
            .begin_write_all(
                Path::parse_literal("key").expect("path"),
                b"must not be sent".to_vec(),
                WriteOptions::default()
                    .with_disposition(WriteDisposition::CreateOrReplace)
                    .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new("expected-etag"))),
            )
            .expect("conditional operation");
        let failure = operation.execute().await.expect_err("HEAD failure");
        assert_eq!(failure.state(), WriteFailureState::NotPublished);
        assert_eq!(control.put_calls(), 0, "HEAD failure precedes PUT commitment");
        Ok(())
    })
    .await
    .expect("HEAD failure does not dispatch PUT");
}

#[tokio::test]
async fn test_if_match_external_object_does_not_issue_ownership_head() {
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("conditional PUT");
        let (request, _) = read_complete_http_request(&mut socket).await;
        assert!(request.starts_with("put "), "external update must not HEAD: {request}");
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"updated\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .expect("conditional PUT response");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "external update must send no ownership HEAD"
        );
    });
    let config = local_http_config(address, "external-if-match");
    let store = local_http_store(&config);
    let filesystem = open_with_control(config, store, TestControl::default()).expect("facade");

    common::http_support::run_http_scenario("external IfMatch update without HEAD", server, || {}, async move {
        let mut operation = filesystem
            .begin_write_all(
                Path::parse_literal("key").expect("path"),
                b"replacement".to_vec(),
                WriteOptions::default()
                    .with_disposition(WriteDisposition::CreateOrReplace)
                    .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new("external-etag"))),
            )
            .expect("conditional operation");
        operation.execute().await.expect("external IfMatch update");
        Ok(())
    })
    .await
    .expect("external IfMatch update sends only the conditional PUT");
}

#[tokio::test]
async fn test_if_match_confirmed_owned_object_does_not_issue_ownership_head() {
    use qubit_fs::metadata::ResourceVersion;
    use qubit_fs::write::WriteOptions;
    use qubit_fs::write::WritePrecondition;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("local listener");
    let address = listener.local_addr().expect("listener address");
    let server = tokio::spawn(async move {
        let (mut create_socket, _) = listener.accept().await.expect("create PUT");
        let (create_request, _) = read_complete_http_request(&mut create_socket).await;
        assert!(create_request.starts_with("put "), "create request: {create_request}");
        let marker = create_request
            .lines()
            .find_map(|line| line.strip_prefix("x-amz-meta-qubit-fixture-create-id: "))
            .expect("create marker")
            .to_owned();
        create_socket
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"initial\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .expect("create response");

        let (mut update_socket, _) = listener.accept().await.expect("conditional update PUT");
        let (update_request, _) = read_complete_http_request(&mut update_socket).await;
        assert!(
            update_request.starts_with("put "),
            "confirmed update must not HEAD: {update_request}"
        );
        assert!(
            update_request.contains(&format!("x-amz-meta-qubit-fixture-create-id: {marker}")),
            "confirmed marker must be preserved on update: {update_request}"
        );
        update_socket
            .write_all(b"HTTP/1.1 200 OK\r\nETag: \"updated\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .expect("update response");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
                .is_err(),
            "confirmed update must send no ownership HEAD"
        );
    });
    let config = local_http_config(address, "confirmed-if-match");
    let store = local_http_store(&config);
    let control = TestControl::default();
    let filesystem = open_with_control(config, store, control).expect("facade");

    common::http_support::run_http_scenario("confirmed IfMatch update without HEAD", server, || {}, async move {
        let path = Path::parse_literal("key").expect("path");
        let mut create = filesystem
            .begin_write_all(
                path.clone(),
                b"initial".to_vec(),
                WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
            )
            .expect("create operation");
        create.execute().await.expect("confirmed create");

        let mut update = filesystem
            .begin_write_all(
                path,
                b"replacement".to_vec(),
                WriteOptions::default()
                    .with_disposition(WriteDisposition::CreateOrReplace)
                    .with_precondition(WritePrecondition::IfMatch(ResourceVersion::new("initial"))),
            )
            .expect("conditional operation");
        update.execute().await.expect("confirmed-owned IfMatch update");
        Ok(())
    })
    .await
    .expect("confirmed-owned update preserves its marker and sends only PUTs");
}

/// Builds the local HTTP endpoint settings used by SDK request boundary tests.
fn local_http_config(address: std::net::SocketAddr, prefix: &str) -> S3ContractConfig {
    S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: prefix.into(),
        allow_http: true,
    }
}

/// Builds a local S3 SDK client without retrying failed test requests.
fn local_http_store(config: &S3ContractConfig) -> Arc<dyn ObjectStore> {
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

async fn read_complete_http_request(socket: &mut tokio::net::TcpStream) -> (String, Option<String>) {
    let mut request = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let count = socket.read(&mut chunk).await.expect("request bytes");
        assert!(count > 0, "request closed before complete body");
        request.extend_from_slice(&chunk[..count]);
        let Some(boundary) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&request[..boundary]).to_ascii_lowercase();
        let content_length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map(str::trim)
            .map(str::parse::<usize>)
            .transpose()
            .expect("valid content length")
            .unwrap_or(0);
        if request.len() >= boundary + 4 + content_length {
            let body = (content_length > 0).then(|| {
                String::from_utf8(request[boundary + 4..boundary + 4 + content_length].to_vec())
                    .expect("UTF-8 HTTP request body")
            });
            return (headers, body);
        }
    }
}

#[tokio::test]
async fn test_rejected_same_key_create_does_not_settle_prior_confirmed_request() {
    use qubit_fs::write::WriteDisposition;
    use qubit_fs::write::WriteOptions;

    let fixture = common::Fixture::memory("request-identity");
    let key = object_store::path::Path::from("request-identity/key");
    fixture.control.arm(TestStage::AfterPutBeforeResult);
    let mut first = fixture
        .filesystem
        .begin_write_all(
            Path::parse_literal("key").unwrap(),
            b"first".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    let mut first_execution = Box::pin(first.execute());
    tokio::select! {
        result = &mut first_execution => panic!("first request should wait after SDK confirmation: {result:?}"),
        () = std::future::poll_fn(|cx| fixture.control.poll_reached(cx)) => {},
    }
    drop(first_execution);
    assert_eq!(fixture.control.created_keys(), vec![key.to_string()]);
    assert_eq!(
        fixture.store.get(&key).await.unwrap().bytes().await.unwrap().as_ref(),
        b"first",
        "independent SDK read confirms the first request's stored content"
    );

    let mut second = fixture
        .filesystem
        .begin_write_all(
            Path::parse_literal("key").unwrap(),
            b"second".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .unwrap();
    let _failure = second
        .execute()
        .await
        .expect_err("same-key create must be explicitly rejected");
    assert!(fixture.control.pending_create_keys().is_empty());
    assert_eq!(fixture.control.created_keys(), vec![key.to_string()]);

    fixture
        .teardown()
        .await
        .expect("confirmed first request is owned and cleanable");
    assert!(fixture.store.head(&key).await.is_err());
}

#[tokio::test]
async fn test_http_put_without_ack_reports_deadline_and_reaps_server() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("listener");
    let address = listener.local_addr().expect("address");
    let (request_received_tx, request_received_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("PUT connection");
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let count = socket.read(&mut chunk).await.expect("PUT request");
            assert!(count > 0, "PUT ended before its complete body");
            request.extend_from_slice(&chunk[..count]);
            if let Some(boundary) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..boundary]).to_ascii_lowercase();
                assert!(headers.starts_with("put "), "{headers}");
                let length: usize = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .expect("content length")
                    .trim()
                    .parse()
                    .expect("numeric content length");
                if request.len() >= boundary + 4 + length {
                    break;
                }
            }
        }
        request_received_tx
            .send(())
            .expect("controlled deadline waits for complete PUT");
        // Keep the connection open without returning an HTTP acknowledgement.
        std::future::pending::<()>().await;
    });

    let config = S3ContractConfig {
        endpoint: format!("http://{address}"),
        bucket: "fixture".into(),
        region: "test-region".into(),
        access_key_id: "test".into(),
        secret_access_key: "test".into(),
        prefix: "inflight".into(),
        allow_http: true,
    };
    let store: Arc<dyn ObjectStore> = Arc::new(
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
            .expect("mock SDK client"),
    );
    let filesystem = open_with_control(config, store, TestControl::default()).expect("facade");
    let mut operation = filesystem
        .begin_write_all(
            Path::parse_literal("key").expect("path"),
            b"payload".to_vec(),
            WriteOptions::default().with_disposition(WriteDisposition::CreateNew),
        )
        .expect("write operation");
    let result = common::http_support::run_http_scenario_until(
        "inflight PUT ACK / response",
        server,
        || {},
        async move {
            let result = operation.execute().await;
            Err(format!("PUT completed without an ACK deadline: {result:?}"))
        },
        async move {
            request_received_rx
                .await
                .expect("server must receive complete PUT before deadline");
        },
        "PUT response deadline reached after complete request",
    )
    .await;
    let error = result.expect_err("unacknowledged PUT must reach its controlled deadline");
    assert!(error.contains("inflight PUT ACK / response"), "{error}");
    assert!(
        error.contains("PUT response deadline reached after complete request"),
        "{error}"
    );
    assert!(error.contains("server task reaped"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn test_http_scenario_deadline_reports_blocked_phase_and_reaps_both_tasks() {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;

    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let server_stopped = Arc::new(AtomicBool::new(false));
    let server_drop_flag = DropFlag(Arc::clone(&server_stopped));
    let server = tokio::spawn(async move {
        let _drop_flag = server_drop_flag;
        std::future::pending::<()>().await;
    });

    let scenario_stopped = Arc::new(AtomicBool::new(false));
    let scenario_drop_flag = DropFlag(Arc::clone(&scenario_stopped));
    let result = common::http_support::run_http_scenario_until(
        "blocked PUT handshake",
        server,
        || {},
        async move {
            let _drop_flag = scenario_drop_flag;
            std::future::pending::<Result<(), String>>().await
        },
        tokio::time::sleep(std::time::Duration::from_secs(60)),
        "PUT handshake deadline reached",
    )
    .await;
    let error = result.expect_err("blocked handshake must hit its controlled deadline");
    assert!(error.contains("blocked PUT handshake"), "{error}");
    assert!(error.contains("PUT handshake deadline reached"), "{error}");
    assert!(error.contains("scenario task reaped"), "{error}");
    assert!(error.contains("server task reaped"), "{error}");
    assert!(scenario_stopped.load(Ordering::SeqCst));
    assert!(server_stopped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn test_http_scenario_panic_preserves_cause_and_reaps_server() {
    use futures_util::FutureExt;
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped_by_server = Arc::clone(&stopped);
    let server = tokio::spawn(async move {
        struct OnDrop(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for OnDrop {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let _drop = OnDrop(stopped_by_server);
        std::future::pending::<()>().await;
    });
    let result = std::panic::AssertUnwindSafe(common::http_support::run_http_scenario(
        "controlled panic",
        server,
        || {},
        async { panic!("scenario cause marker") },
    ))
    .catch_unwind()
    .await;
    let panic = result.expect_err("scenario panic must be rethrown");
    assert!(
        panic
            .downcast_ref::<String>()
            .is_some_and(|message| message.contains("scenario cause marker"))
            || panic
                .downcast_ref::<&'static str>()
                .is_some_and(|message| message.contains("scenario cause marker"))
    );
    assert!(
        stopped.load(std::sync::atomic::Ordering::SeqCst),
        "server must be reaped before panic resumes"
    );
}

#[tokio::test]
async fn test_scenario_error_preserves_release_panic_and_server_reap() {
    let server = tokio::spawn(async { std::future::pending::<()>().await });
    let result = common::http_support::run_http_scenario(
        "scenario and release faults",
        server,
        || panic!("release gate cause"),
        async { Err("scenario primary cause".into()) },
    )
    .await;
    let error = result.expect_err("scenario error remains a failure");
    assert!(error.contains("scenario primary cause"), "{error}");
    assert!(error.contains("release gate panicked: release gate cause"), "{error}");
    assert!(error.contains("server task reaped"), "{error}");
}

#[tokio::test]
async fn test_server_panic_preserves_release_panic_and_reports_terminal_state() {
    use futures_util::FutureExt;
    let diagnostics = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&diagnostics);
    let server = tokio::spawn(async { panic!("server primary cause") });
    let result = std::panic::AssertUnwindSafe(common::http_support::run_http_scenario_until_reporting(
        "server and release faults",
        server,
        || panic!("release secondary cause"),
        async { Ok(()) },
        std::future::pending::<()>(),
        "controlled deadline",
        move |diagnostic| recorded.lock().unwrap().push(diagnostic),
    ))
    .catch_unwind()
    .await;
    let panic = result.expect_err("server task panic must remain primary");
    assert!(
        panic
            .downcast_ref::<String>()
            .is_some_and(|message| message.contains("server primary cause"))
            || panic
                .downcast_ref::<&'static str>()
                .is_some_and(|message| message.contains("server primary cause"))
    );
    let diagnostics = diagnostics.lock().unwrap().join("\n");
    assert!(diagnostics.contains("server primary cause"), "{diagnostics}");
    assert!(diagnostics.contains("release secondary cause"), "{diagnostics}");
    assert!(diagnostics.contains("server task terminated"), "{diagnostics}");
}

#[tokio::test]
async fn test_deadline_reports_release_panic_and_both_reap_outcomes() {
    let server = tokio::spawn(async { std::future::pending::<()>().await });
    let result = common::http_support::run_http_scenario_until(
        "deadline and release faults",
        server,
        || panic!("deadline release cause"),
        std::future::pending::<Result<(), String>>(),
        async {},
        "controlled deadline reached",
    )
    .await;
    let error = result.expect_err("controlled deadline must fail");
    assert!(error.contains("controlled deadline reached"), "{error}");
    assert!(
        error.contains("release gate panicked: deadline release cause"),
        "{error}"
    );
    assert!(error.contains("scenario task reaped"), "{error}");
    assert!(error.contains("server task reaped"), "{error}");
}
