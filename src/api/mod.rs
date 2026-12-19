//! Web API：路由装配、认证、横切中间件与安全响应头。

pub mod auth;
pub mod files;
pub mod formats;
pub mod health;
pub mod jobs;
pub mod middleware;
pub mod print;
pub mod printers;

#[cfg(test)]
mod flow_tests;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, header};
use axum::routing::{get, post};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::api::middleware as common_middleware;
use crate::error::AppError;
use crate::state::AppState;

/// 未匹配的 API 路径返回统一 JSON 404（避免落入静态前端 fallback）。
async fn api_fallback() -> AppError {
    AppError::NotFound
}

/// JSON 请求体上限：打印请求只有几个 id 与选项。
const JSON_BODY_LIMIT: usize = 64 * 1024;
/// multipart 包装（boundary、字段头）的余量；文件大小本身由 `write_field` 统计。
const MULTIPART_HEADROOM: usize = 64 * 1024;

/// `/api` 业务路由：鉴权、超时、指标与错误信封都在这里装配。
fn api_router(state: &Arc<AppState>) -> Router {
    let upload_limit = state
        .config
        .max_upload_bytes
        .saturating_add(MULTIPART_HEADROOM);
    Router::new()
        // 上传额度只给 multipart 路由，并给包装开销留余量：否则大小恰好等于
        // `JUST_PRINT_MAX_UPLOAD_BYTES` 的文件会因多出几百字节的字段头被 413。
        .route(
            "/files",
            post(files::upload).layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route("/files/{id}", get(files::preview).delete(files::delete))
        .route("/formats", get(formats::list))
        .route("/printers", get(printers::list))
        .route("/print", post(print::submit))
        .route("/jobs", get(jobs::list))
        .route("/jobs/{id}", get(jobs::get).delete(jobs::cancel))
        .route("/auth", get(auth::scope))
        .route("/metrics", get(health::metrics))
        .fallback(api_fallback)
        // 其余路由只收 JSON。沿用上传额度会让一个 64 MiB 的 JSON 体进入幂等
        // 指纹、任务登记表与内存。
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(state),
            auth::require_auth,
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(Arc::clone(state))
}

/// 构建完整路由：`/api` 业务接口、`/mcp` 控制面、票据上传、健康检查与静态前端。
pub fn router(state: &Arc<AppState>) -> Router {
    let web_dir = state.config.web_dir.clone();
    let index = web_dir.join("index.html");
    let api = api_router(state);
    let mcp = crate::mcp::router(state, api.clone()).layer(SetResponseHeaderLayer::overriding(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    ));
    let uploads = Router::new()
        .route("/uploads/{ticket}", post(files::upload_by_ticket))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .with_state(Arc::clone(state));

    let ready_state = Arc::clone(state);
    let readyz = move || {
        let ready_state = Arc::clone(&ready_state);
        async move { health::readyz(ready_state).await }
    };

    Router::new()
        .route("/healthz", get(health::healthz))
        .route("/readyz", get(readyz))
        .merge(uploads)
        .nest("/api", api)
        .merge(mcp)
        .fallback_service(ServeDir::new(web_dir).not_found_service(ServeFile::new(index)))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; \
                 script-src 'self'; connect-src 'self'; frame-src 'self' blob:; object-src 'none'; \
                 base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
            ),
        ))
        // 公共横切行为覆盖 API、MCP、票据上传与健康检查；这三个 `from_fn`
        // 只包裹响应建立过程，不会把静态文件或 SSE 正文整段缓冲。
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(state),
            common_middleware::timeout,
        ))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(state),
            common_middleware::track,
        ))
        .layer(axum::middleware::from_fn(
            common_middleware::request_context,
        ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::config::Config;
    use crate::state::AppState;

    fn test_config(web_dir: std::path::PathBuf) -> Config {
        Config {
            addr: std::net::SocketAddr::from(([127, 0, 0, 1], 8080)),
            web_dir,
            token: Arc::from("test-token"),
            previous_token: None,
            read_token: None,
            cups_server: "127.0.0.1:631".to_string(),
            cups_scheme: "ipp".to_string(),
            max_upload_bytes: 64 * 1024 * 1024,
            max_temp_bytes: 1024 * 1024 * 1024,
            conversion_timeout: Duration::from_mins(2),
            conversion_slots: 2,
            cleanup_interval: Duration::from_mins(1),
            temp_ttl: Duration::from_mins(30),
            ipp_timeout: Duration::from_secs(15),
            printer_cache_ttl: Duration::from_secs(10),
            job_cache_ttl: Duration::from_secs(2),
            idempotency_ttl: Duration::from_mins(10),
            idempotency_wait: Duration::from_secs(5),
            upload_slots: 4,
            request_timeout: Duration::from_mins(5),
            shutdown_timeout: Duration::from_secs(30),
            ready_timeout: Duration::from_secs(3),
            public_base_url: None,
        }
    }

    fn test_state(web_dir: std::path::PathBuf) -> Option<Arc<AppState>> {
        let temp_dir = std::env::temp_dir().join("just-print-test");
        let _ = std::fs::create_dir_all(&temp_dir);
        let state = AppState::new(test_config(web_dir), temp_dir);
        state.ok().map(Arc::new)
    }

    fn temp_web_dir() -> std::path::PathBuf {
        let temp = std::env::temp_dir().join(format!("just-print-test-{}", crate::ids::new_id()));
        let _ = std::fs::create_dir_all(&temp);
        let _ = std::fs::write(temp.join("index.html"), "<div id=\"app\"></div>");
        temp
    }

    async fn response_body(app: axum::Router, request: Request<Body>) -> (StatusCode, String) {
        let response = app
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await;
        let Ok(bytes) = bytes else {
            return (status, String::new());
        };
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn response_details(
        app: &axum::Router,
        request: Request<Body>,
    ) -> (StatusCode, axum::http::HeaderMap, String) {
        let response = app
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await;
        let body = bytes.map_or_else(
            |_| String::new(),
            |bytes| String::from_utf8_lossy(&bytes).into_owned(),
        );
        (status, headers, body)
    }

    fn token_state(
        web_dir: std::path::PathBuf,
        token: String,
        previous: Option<String>,
        read: Option<String>,
    ) -> Option<Arc<AppState>> {
        let temp_dir =
            std::env::temp_dir().join(format!("just-print-test-{}", crate::ids::new_id()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let mut config = test_config(web_dir);
        config.token = Arc::from(token);
        config.previous_token = previous.map(Arc::from);
        config.read_token = read.map(Arc::from);
        AppState::new(config, temp_dir).ok().map(Arc::new)
    }

    /// 票据上传通道：一次性、PDF-only、不需要 Bearer。
    #[tokio::test]
    async fn ticket_upload_accepts_pdf_exactly_once() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let Some(ticket) = state.tickets.issue("probe.pdf".to_string()) else {
            return;
        };
        let pdf = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n".to_vec();
        let Ok(request) = Request::builder()
            .uri(format!("/uploads/{ticket}"))
            .method("POST")
            .body(Body::from(pdf))
        else {
            return;
        };
        let (status, body) = response_body(app.clone(), request).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(body.contains("\"name\":\"probe.pdf\""));

        // 票据只能兑换一次。
        let Ok(request) = Request::builder()
            .uri(format!("/uploads/{ticket}"))
            .method("POST")
            .body(Body::from("%PDF-1.4".as_bytes().to_vec()))
        else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.contains("invalid_ticket"));
    }

    #[tokio::test]
    async fn ticket_upload_rejects_non_pdf() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let Some(ticket) = state.tickets.issue("note.txt".to_string()) else {
            return;
        };
        let Ok(request) = Request::builder()
            .uri(format!("/uploads/{ticket}"))
            .method("POST")
            .body(Body::from("hello".as_bytes().to_vec()))
        else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert!(body.contains("PDF"), "{body}");
    }

    /// MCP 端点：无令牌 401，带令牌可列出七个工具。
    #[tokio::test]
    async fn mcp_endpoint_requires_token_and_lists_tools() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let payload = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{",
            "\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",",
            "\"io.modelcontextprotocol/clientCapabilities\":{}}}}"
        );
        let request = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header("mcp-method", "tools/list")
            .body(Body::from(payload.to_string()));
        let Ok(request) = request else { return };
        let (status, _) = response_body(app.clone(), request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let request = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header("mcp-method", "tools/list")
            .body(Body::from(payload.to_string()));
        let Ok(request) = request else { return };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for tool in [
            "create_upload_ticket",
            "print_document",
            "get_device",
            "cancel_job",
        ] {
            assert!(body.contains(tool), "缺少工具 {tool}: {body}");
        }
    }

    /// 公共中间件必须覆盖健康检查、MCP 与票据通道，而不只是 /api。
    #[tokio::test]
    async fn common_middleware_covers_health_mcp_and_tickets() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let Ok(request) = Request::builder()
            .uri("/healthz")
            .header("x-request-id", "probe-123")
            .body(Body::empty())
        else {
            return;
        };
        let response = app
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        assert_eq!(
            response
                .headers()
                .get("x-request-id")
                .and_then(|value| value.to_str().ok()),
            Some("probe-123")
        );
        assert_eq!(
            response
                .headers()
                .get("x-content-type-options")
                .and_then(|value| value.to_str().ok()),
            Some("nosniff")
        );

        let Ok(request) = Request::builder()
            .uri("/uploads/not-a-ticket")
            .method("POST")
            .body(Body::empty())
        else {
            return;
        };
        let response = app
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
        assert!(
            response.headers().contains_key("x-request-id"),
            "票据上传也应带请求 id"
        );

        let Ok(request) = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header("x-just-print-device", "office/../../etc")
            .body(Body::empty())
        else {
            return;
        };
        let response = app
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
    }

    #[tokio::test]
    async fn mcp_legacy_initialize_handshake_is_still_supported() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let payload = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{",
            "\"protocolVersion\":\"2025-11-25\",\"capabilities\":{},",
            "\"clientInfo\":{\"name\":\"compat-test\",\"version\":\"1.0.0\"}}}"
        );
        let Ok(request) = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2025-11-25")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(payload.to_string()))
        else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body.contains("2025-11-25") || body.contains("2025-06-18"),
            "legacy initialize 应协商出受支持的协议版本: {body}"
        );
    }

    #[tokio::test]
    async fn mcp_device_cache_recovers_instead_of_rejecting_new_devices() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let payload = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\",\"params\":{",
            "\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",",
            "\"io.modelcontextprotocol/clientCapabilities\":{}}}}"
        );
        for index in 0..40 {
            let request = Request::builder()
                .uri("/mcp")
                .method("POST")
                .header(header::HOST, "localhost")
                .header("mcp-protocol-version", "2026-07-28")
                .header("x-just-print-device", format!("printer-{index}"))
                .header(header::AUTHORIZATION, "Bearer test-token")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header("mcp-method", "tools/list")
                .body(Body::from(payload.to_string()));
            let Ok(request) = request else { return };
            let (status, body) = response_body(app.clone(), request).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "第 {index} 个设备应能使用（容量应可回收）: {body}"
            );
        }
    }

    #[tokio::test]
    async fn unknown_api_path_returns_json_404() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/does-not-exist")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .body(Body::empty());
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(body.contains("\"code\":\"not_found\""));
        assert!(!body.contains("<!doctype"));
    }

    #[tokio::test]
    async fn oversized_upload_returns_413_envelope() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let mut payload = Vec::with_capacity(65 * 1024 * 1024);
        payload.extend_from_slice(
            b"--probe\r\nContent-Disposition: form-data; name=\"file\"; filename=\"big.bin\"\r\n\r\n",
        );
        payload.resize(65 * 1024 * 1024, b'x');
        payload.extend_from_slice(b"\r\n--probe--\r\n");
        let request = Request::builder()
            .uri("/api/files")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=probe")
            .body(Body::from(payload));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(body.contains("\"code\":\"payload_too_large\""));
    }

    #[tokio::test]
    async fn unauthenticated_unknown_api_path_returns_401() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/does-not-exist")
            .body(Body::empty());
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.contains("\"code\":\"unauthorized\""));
    }

    #[tokio::test]
    async fn access_tokens_enforce_scopes_and_rotation() {
        let token = "a".repeat(32);
        let previous = "b".repeat(32);
        let read = "c".repeat(32);
        let Some(state) = token_state(
            temp_web_dir(),
            token.clone(),
            Some(previous.clone()),
            Some(read.clone()),
        ) else {
            return;
        };
        let app = super::router(&state);

        for (value, expected_scope) in [
            (token.as_str(), "full"),
            (previous.as_str(), "full"),
            (read.as_str(), "read"),
        ] {
            let Ok(request) = Request::builder()
                .uri("/api/auth")
                .header(header::AUTHORIZATION, format!("Bearer {value}"))
                .body(Body::empty())
            else {
                return;
            };
            let (status, _, body) = response_details(&app, request).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(
                body.contains(&format!("\"scope\":\"{expected_scope}\"")),
                "{body}"
            );
        }

        let Ok(request) = Request::builder()
            .uri("/api/print")
            .method("POST")
            .header(header::AUTHORIZATION, format!("Bearer {read}"))
            .body(Body::empty())
        else {
            return;
        };
        let (status, _, body) = response_details(&app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("\"code\":\"forbidden\""), "{body}");

        let Ok(request) = Request::builder()
            .uri("/mcp")
            .method("POST")
            .header(header::AUTHORIZATION, format!("Bearer {read}"))
            .body(Body::empty())
        else {
            return;
        };
        let (status, _, body) = response_details(&app, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body.contains("\"code\":\"forbidden\""), "{body}");
    }

    #[tokio::test]
    async fn unauthorized_response_has_challenge_header() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let Ok(request) = Request::builder().uri("/api/formats").body(Body::empty()) else {
            return;
        };
        let (status, headers, body) = response_details(&app, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(
            headers
                .get(header::WWW_AUTHENTICATE)
                .and_then(|value| value.to_str().ok()),
            Some("Bearer")
        );
    }

    #[tokio::test]
    async fn repeated_auth_failures_are_rate_limited_but_valid_tokens_pass() {
        let token = "a".repeat(32);
        let Some(state) = token_state(temp_web_dir(), token.clone(), None, None) else {
            return;
        };
        let app = super::router(&state);
        for _ in 0..crate::auth_throttle::MAX_FAILURES_PER_WINDOW {
            let Ok(request) = Request::builder().uri("/api/formats").body(Body::empty()) else {
                return;
            };
            let (status, _, _) = response_details(&app, request).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        let Ok(request) = Request::builder().uri("/api/formats").body(Body::empty()) else {
            return;
        };
        let (status, headers, body) = response_details(&app, request).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        assert!(body.contains("\"code\":\"too_many_requests\""), "{body}");
        assert!(headers.contains_key(header::RETRY_AFTER));

        let Ok(request) = Request::builder()
            .uri("/api/formats")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
        else {
            return;
        };
        let (status, _, _) = response_details(&app, request).await;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_ne!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn malformed_json_body_returns_400_envelope() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/print")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{not json"));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("\"code\":\"bad_request\""));
        assert!(body.contains("JSON 解析失败"));
    }

    #[tokio::test]
    async fn wrong_typed_json_body_returns_400_envelope() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/print")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{\"file_id\":123}"));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("\"code\":\"bad_request\""));
    }

    #[tokio::test]
    async fn non_multipart_upload_returns_400_envelope() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/files")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("\"code\":\"bad_request\""));
        assert!(body.contains("multipart 请求不合法"));
    }

    #[tokio::test]
    async fn invalid_idempotency_key_returns_400() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder()
            .uri("/api/print")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", "bad\nkey")
            .body(Body::from("{\"file_id\":\"a\",\"printer_id\":\"b\"}"));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("\"code\":\"bad_request\""));
    }

    #[tokio::test]
    async fn health_and_ready_endpoints_do_not_require_auth() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let request = Request::builder().uri("/healthz").body(Body::empty());
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "ok");
    }

    /// 回归：真实 multipart 正文必须能被解析（曾因未释放 field 导致
    /// "failed to lock multipart state" 而误报 400）。
    #[tokio::test]
    async fn multipart_upload_body_is_parsed() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let payload = concat!(
            "--probe\r\n",
            "Content-Disposition: form-data; name=\"note\"\r\n\r\n",
            "ignored\r\n",
            "--probe\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"sample.txt\"\r\n",
            "Content-Type: text/plain\r\n\r\n",
            "hello just-print\r\n",
            "--probe--\r\n"
        );
        let request = Request::builder()
            .uri("/api/files")
            .method("POST")
            .header(header::HOST, "localhost")
            .header("mcp-protocol-version", "2026-07-28")
            .header("x-just-print-device", "office")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=probe")
            .body(Body::from(payload));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        // 无 LibreOffice 时为 422 conversion_failed；有则为 201。
        // 关键是 multipart 必须解析成功，而不是 400。
        assert_ne!(
            status,
            StatusCode::BAD_REQUEST,
            "multipart should parse: {body}"
        );
        assert!(
            !body.contains("multipart 解析失败"),
            "unexpected parse error: {body}"
        );
    }

    /// 回归：未命中路由的请求不得按原始路径打指标标签——随机路径会在注册表里
    /// 造出无限多条时间序列，直到内存耗尽。
    #[tokio::test]
    async fn unmatched_paths_do_not_create_metric_series() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        for path in [
            "/assets/one.js",
            "/assets/two.js",
            "/api/nope",
            "/api/nope-2",
        ] {
            let Ok(request) = Request::builder()
                .uri(path)
                .header(header::AUTHORIZATION, "Bearer test-token")
                .body(Body::empty())
            else {
                return;
            };
            let _ = response_body(app.clone(), request).await;
        }
        let rendered = state.metrics.render();
        let routes = rendered
            .lines()
            .filter(|line| line.starts_with("just_print_request_duration_seconds_count{"))
            .count();
        assert_eq!(
            routes, 2,
            "未命中路由只应有 /* 与 /api/* 两个标签: {rendered}"
        );
    }

    /// JSON 路由只接受很小的请求体：超限返回 413，而不是进入幂等指纹与登记表。
    #[tokio::test]
    async fn oversized_json_body_returns_413_envelope() {
        let Some(state) = test_state(temp_web_dir()) else {
            return;
        };
        let app = super::router(&state);
        let payload = format!(
            "{{\"file_id\":\"a\",\"printer_id\":\"b\",\"options\":{{\"k\":\"{}\"}}}}",
            "x".repeat(256 * 1024)
        );
        let request = Request::builder()
            .uri("/api/print")
            .method("POST")
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(payload));
        let Ok(request) = request else {
            return;
        };
        let (status, body) = response_body(app, request).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
        assert!(body.contains("\"code\":\"payload_too_large\""));
    }
}
