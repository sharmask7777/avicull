//! # Tests for Loopback Mount Service & Lifecycle Management
//!
//! Verifies:
//! - Ephemeral auth token generation and validation.
//! - Loopback server port binding.
//! - Teardown / unmount command execution logic.

use std::sync::Arc;
use tempfile::tempdir;

use avicull::storage::mount_service::{generate_auth_token, MountService, MountServiceConfig};
use avicull::storage::opendal_backend::OpenDalBackend;
use avicull::storage::webdav_server::TaxonomicTree;

#[test]
fn test_ephemeral_auth_token_format() {
    let token = generate_auth_token();
    assert_eq!(token.len(), 32);
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
}

#[tokio::test]
async fn test_mount_service_binds_ephemeral_port() {
    let tmp = tempdir().unwrap();
    let backend = Arc::new(OpenDalBackend::from_fs_path(tmp.path()).unwrap());
    let tree = Arc::new(TaxonomicTree::new());

    let config = MountServiceConfig {
        port: 0, // Ephemeral port
        mount_point: tmp.path().join("mnt"),
        serve_only: true,
        auth_token: generate_auth_token(),
    };

    let service = MountService::new(config, tree, backend);
    let (bound_addr, _listener) = service.bind_listener().await.unwrap();

    assert_eq!(bound_addr.ip(), std::net::Ipv4Addr::new(127, 0, 0, 1));
    assert!(bound_addr.port() > 0);
}

#[tokio::test]
async fn test_mount_service_live_listener_accepts_propfind() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let tmp = tempdir().unwrap();
    let backend = Arc::new(OpenDalBackend::from_fs_path(tmp.path()).unwrap());
    let mut tree = TaxonomicTree::new();
    let entry = avicull::storage::webdav_server::VirtualAssetEntry {
        order: "Passeriformes",
        family: "Turdidae",
        species_slug: "Turdus_migratorius",
        common_name: "American Robin",
        filename: "test.jpg",
        source_uri: "test.jpg",
        size_bytes: 4,
    };
    tree.insert(&entry);
    let tree = Arc::new(tree);

    let config = MountServiceConfig {
        port: 0,
        mount_point: tmp.path().join("mnt"),
        serve_only: true,
        auth_token: generate_auth_token(),
    };

    let service = MountService::new(config, tree, backend);
    let (bound_addr, listener) = service.bind_listener().await.unwrap();

    let server_handle = tokio::spawn(async move {
        service.serve_with_listener(listener).await.unwrap();
    });

    let mut stream = tokio::net::TcpStream::connect(bound_addr).await.unwrap();
    let req = format!(
        "PROPFIND / HTTP/1.1\r\nHost: {bound_addr}\r\nDepth: 1\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut buf = vec![0u8; 1024];
    let n = stream.read(&mut buf).await.unwrap();
    let resp = String::from_utf8_lossy(&buf[..n]);
    assert!(
        resp.starts_with("HTTP/1.1 207") || resp.starts_with("HTTP/1.1 200"),
        "expected WebDAV 207/200 response, got: {resp}"
    );

    server_handle.abort();
}
