use lomus_core::{ApiErrorBody, InitDeviceRequest, InitDeviceResponse};
use lomus_server::{ServerConfig, router};
use reqwest::StatusCode;
use sqlx::PgPool;
use tokio::net::TcpListener;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn init_device_requires_valid_bootstrap_secret_and_registers_device(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "top-secret-bootstrap").await;
    let client = reqwest::Client::new();

    // Wrong bootstrap secret is rejected with 401.
    let bad_resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: "linux-pc".to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "wrong-secret".to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::UNAUTHORIZED);
    let err_body: ApiErrorBody = bad_resp.json().await.unwrap();
    assert_eq!(err_body.code, "invalid_bootstrap_secret");

    // Valid secret registers the Device and returns a bearer token + catalog_seq.
    let ok_resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: "linux-pc".to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "top-secret-bootstrap".to_string(),
            tls_fingerprint: Some("deadbeef".to_string()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let body: InitDeviceResponse = ok_resp.json().await.unwrap();
    assert_eq!(body.catalog_seq, 0);
    assert!(!body.bearer_token.is_empty());

    // Duplicate Device name is rejected with 409 Conflict.
    let dup_resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: "linux-pc".to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "top-secret-bootstrap".to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn healthz_returns_200_when_postgres_is_reachable_and_503_when_unreachable(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "top-secret-bootstrap").await;
    let client = reqwest::Client::new();

    let ok_resp = client
        .get(format!("{base_url}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);

    pool.close().await;

    let fail_resp = client
        .get(format!("{base_url}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(fail_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[test]
fn resolve_bind_addr_prefers_lomus_bind_addr_then_port_then_default() {
    assert_eq!(
        lomus_server::resolve_bind_addr_from(Some("127.0.0.1:9001"), Some("10000")),
        "127.0.0.1:9001"
    );
    assert_eq!(
        lomus_server::resolve_bind_addr_from(Some("   "), Some("10000")),
        "0.0.0.0:10000"
    );
    assert_eq!(
        lomus_server::resolve_bind_addr_from(None, Some("10000")),
        "0.0.0.0:10000"
    );
    assert_eq!(
        lomus_server::resolve_bind_addr_from(None, Some("")),
        "0.0.0.0:8080"
    );
    assert_eq!(
        lomus_server::resolve_bind_addr_from(None, None),
        "0.0.0.0:8080"
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn serve_with_shutdown_stops_cleanly_when_signal_fires(pool: PgPool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: "top-secret-bootstrap".to_string(),
            r2: None,
        },
    );
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let server_handle = tokio::spawn(async move {
        lomus_server::serve_with_shutdown(listener, app, async move {
            let _ = rx.await;
        })
        .await
    });

    let resp = reqwest::Client::new()
        .get(format!("http://{addr}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let _ = tx.send(());
    let serve_res = tokio::time::timeout(std::time::Duration::from_secs(5), server_handle)
        .await
        .expect("server should shut down within timeout")
        .expect("server task should not panic");
    serve_res.expect("serve_with_shutdown should return Ok(())");
}
