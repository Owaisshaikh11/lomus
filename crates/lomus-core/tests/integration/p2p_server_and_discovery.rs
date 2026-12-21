use lomus_core::{
    DeviceAnnouncement, DeviceDiscovery, LocalStore, MdnsDeviceDiscovery, P2pHealthResponse,
    P2pServerConfig, build_pinned_https_client, detect_lan_ipv4, device_https_base_url,
    generate_tls_identity, is_tailscale_ip, parse_http_range, start_p2p_server,
};
use reqwest::StatusCode;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

#[test]
fn parse_http_range_handles_open_closed_suffix_and_invalid_ranges() {
    assert_eq!(parse_http_range("bytes=0-9", 100), Some((0, 9)));
    assert_eq!(parse_http_range("bytes=50-", 100), Some((50, 99)));
    assert_eq!(parse_http_range("bytes=90-500", 100), Some((90, 99)));
    assert_eq!(parse_http_range("bytes=-10", 100), Some((90, 99)));
    assert_eq!(parse_http_range("bytes=-500", 100), Some((0, 99)));
    assert_eq!(parse_http_range("bytes=100-", 100), None);
    assert_eq!(parse_http_range("bytes=20-10", 100), None);
    assert_eq!(parse_http_range("bytes=0-0", 0), None);
    assert_eq!(parse_http_range("bytes=0-1,2-3", 100), None);
}

#[test]
fn detects_tailscale_cgnat_and_ula_ranges() {
    assert!(is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1))));
    assert!(is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(
        100, 127, 255, 254
    ))));
    assert!(!is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))));
    assert!(!is_tailscale_ip(IpAddr::V4(Ipv4Addr::new(
        100, 63, 255, 255
    ))));
    assert!(is_tailscale_ip(IpAddr::V6(Ipv6Addr::new(
        0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 1
    ))));
}

#[tokio::test]
async fn p2p_https_server_enforces_tls_fingerprint_and_serves_http_ranges() {
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(lib_root.join("Favorites")).unwrap();

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.flac");
    let flac_bytes = fs::read(&fixture).unwrap();
    assert!(flac_bytes.len() > 2048);

    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();

    fs::write(lib_root.join("Favorites").join("Sample.flac"), &flac_bytes).unwrap();
    let summary = lomus_core::scan_library(&store, &lib_root).unwrap();
    assert_eq!(summary.scanned_files, 1);

    let track_id = store
        .pending_outbox()
        .unwrap()
        .into_iter()
        .find(|i| i.entity_type == lomus_core::CatalogEntityType::Track)
        .unwrap()
        .entity_id;

    let identity = generate_tls_identity("linux-pc").unwrap();
    let server = start_p2p_server(
        store.clone(),
        P2pServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            device_id,
            library_root: lib_root.clone(),
            identity: identity.clone(),
        },
    )
    .await
    .unwrap();

    let base_url = device_https_base_url(server.local_addr());

    // Matching fingerprint connects cleanly and returns health + full/range blobs.
    let pinned_client = build_pinned_https_client(&identity.fingerprint).unwrap();
    let health_resp = pinned_client
        .get(format!("{base_url}/p2p/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health: P2pHealthResponse = health_resp.json().await.unwrap();
    assert_eq!(health.device_id, device_id);
    assert_eq!(health.tls_fingerprint, identity.fingerprint);

    let full_resp = pinned_client
        .get(format!("{base_url}/p2p/v1/blobs/track/{track_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(full_resp.status(), StatusCode::OK);
    assert_eq!(
        full_resp
            .headers()
            .get("accept-ranges")
            .and_then(|v| v.to_str().ok()),
        Some("bytes")
    );
    let full_bytes = full_resp.bytes().await.unwrap();
    assert_eq!(full_bytes.as_ref(), flac_bytes.as_slice());

    let range_resp = pinned_client
        .get(format!("{base_url}/p2p/v1/blobs/track/{track_id}"))
        .header("range", "bytes=512-1535")
        .send()
        .await
        .unwrap();
    assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        range_resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok()),
        Some(format!("bytes 512-1535/{}", flac_bytes.len()).as_str())
    );
    let range_bytes = range_resp.bytes().await.unwrap();
    assert_eq!(range_bytes.as_ref(), &flac_bytes[512..1536]);

    let bad_range_resp = pinned_client
        .get(format!("{base_url}/p2p/v1/blobs/track/{track_id}"))
        .header("range", format!("bytes={}-", flac_bytes.len() + 10))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_range_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // Mismatched fingerprint MUST be rejected at the TLS layer.
    let wrong_client = build_pinned_https_client(&"0".repeat(64)).unwrap();
    let err = wrong_client
        .get(format!("{base_url}/p2p/v1/health"))
        .send()
        .await
        .unwrap_err();
    assert!(err.is_connect() || err.is_request());

    server.shutdown().await;
}

#[test]
fn mdns_peer_discovery_registers_and_discovers_on_local_network() {
    if detect_lan_ipv4().is_none() {
        // Offline environments with loopback-only networking cannot multicast mDNS.
        return;
    }

    let mdns = MdnsDeviceDiscovery;
    let remote_device_id = Uuid::new_v4();
    let self_id = Uuid::new_v4();
    let guard = mdns
        .register(&DeviceAnnouncement {
            device_id: remote_device_id,
            device_name: "mdns-test-device".to_string(),
            port: 45123,
            tls_fingerprint: "ab".repeat(32),
            bind_ip: None,
        })
        .unwrap();

    let discovered = mdns.discover(self_id, Duration::from_secs(2)).unwrap();
    drop(guard);

    let found = discovered
        .iter()
        .find(|p| p.device_id == remote_device_id)
        .expect("mDNS should discover registered local Device");
    assert_eq!(found.addr.port(), 45123);
    assert_eq!(
        found.tls_fingerprint.as_deref(),
        Some("ab".repeat(32).as_str())
    );
}

#[tokio::test]
async fn p2p_https_server_serves_uncached_embedded_cover_art_with_ranges() {
    use lomus_core::{
        EmbeddedTags, cover_art_from_bytes, inspect_audio_file, scan_library,
        write_tags_to_temp_and_verify,
    };

    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(lib_root.join("Favorites")).unwrap();

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.flac");
    let flac_path = lib_root.join("Favorites").join("art.flac");
    fs::copy(&fixture, &flac_path).unwrap();

    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&32u32.to_be_bytes());
    png.extend_from_slice(&24u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0]);
    png.extend_from_slice(&0u32.to_be_bytes());
    png.extend_from_slice(&0u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&0u32.to_be_bytes());

    let art = cover_art_from_bytes(png).unwrap();
    let initial = inspect_audio_file(&flac_path).unwrap();
    let tmp_tagged = write_tags_to_temp_and_verify(
        &lib_root,
        &flac_path,
        &initial.codec,
        &initial.stream_hash,
        &EmbeddedTags {
            title: Some("Art Test".to_string()),
            cover_art: Some(art.clone()),
            ..EmbeddedTags::default()
        },
    )
    .unwrap();
    fs::rename(&tmp_tagged, &flac_path).unwrap();

    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:0", &lib_root)
        .unwrap();
    let _ = scan_library(&store, &lib_root).unwrap();
    assert!(
        !lib_root
            .join(".lomus")
            .join("art")
            .join(&art.art_hash)
            .exists()
    );

    let identity = generate_tls_identity(&device_id.to_string()).unwrap();
    let server = start_p2p_server(
        store,
        P2pServerConfig {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            device_id,
            library_root: lib_root.clone(),
            identity: identity.clone(),
        },
    )
    .await
    .unwrap();

    let client = build_pinned_https_client(&identity.fingerprint).unwrap();
    let url = format!(
        "{}/p2p/v1/blobs/cover_art/{}",
        device_https_base_url(server.local_addr()),
        art.art_hash
    );

    let full_resp = client.get(&url).send().await.unwrap();
    assert_eq!(full_resp.status(), StatusCode::OK);
    assert_eq!(
        full_resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    assert_eq!(
        full_resp.bytes().await.unwrap().as_ref(),
        art.bytes.as_slice()
    );

    let range_resp = client
        .get(&url)
        .header(reqwest::header::RANGE, "bytes=0-7")
        .send()
        .await
        .unwrap();
    assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(range_resp.bytes().await.unwrap().as_ref(), &art.bytes[0..8]);

    let oob_resp = client
        .get(&url)
        .header(reqwest::header::RANGE, "bytes=99999-")
        .send()
        .await
        .unwrap();
    assert_eq!(oob_resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

    // Serving on demand must not materialize a duplicate file in `.lomus/art/`.
    assert!(
        !lib_root
            .join(".lomus")
            .join("art")
            .join(&art.art_hash)
            .exists()
    );

    server.shutdown().await;
}
