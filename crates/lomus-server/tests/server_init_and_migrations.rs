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
