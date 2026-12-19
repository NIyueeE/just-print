//! 全链路集成测试：上传 PDF → 提交打印（含幂等）→ 任务查询/取消 → 文件删除。
//!
//! 用进程内假 IPP 服务端（HTTP + IPP 编解码）驱动完整路由，覆盖跨模块的
//! 状态流转，而不是只测纯函数。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ipp::attribute::IppAttribute;
use ipp::model::{DelimiterTag, IppVersion, Operation, StatusCode as IppStatus};
use ipp::parser::IppParser;
use ipp::prelude::IppRequestResponse;
use ipp::value::IppValue;
use tokio::net::TcpListener;
use tower::ServiceExt;

use crate::config::Config;
use crate::state::AppState;

fn add_attribute(
    response: &mut IppRequestResponse,
    group: DelimiterTag,
    name: &str,
    value: IppValue,
) {
    if let Ok(attribute) = IppAttribute::with_name(name, value) {
        response.attributes_mut().add(group, attribute);
    }
}

fn keyword(value: &str) -> IppValue {
    IppValue::new_keyword(value).unwrap_or(IppValue::NoValue)
}

fn add_printer_attributes(response: &mut IppRequestResponse) {
    for (name, value) in [
        ("printer-name", keyword("FAKE")),
        (
            "printer-info",
            IppValue::new_text_without_language("Fake Printer").unwrap_or(IppValue::NoValue),
        ),
        (
            "printer-state",
            IppValue::new_enum(3).unwrap_or(IppValue::NoValue),
        ),
        ("printer-is-accepting-jobs", IppValue::new_boolean(true)),
        (
            "media-supported",
            IppValue::Array(vec![keyword("iso_a4_210x297mm")]),
        ),
        (
            "sides-supported",
            IppValue::Array(vec![keyword("one-sided"), keyword("two-sided-long-edge")]),
        ),
        (
            "copies-supported",
            IppValue::RangeOfInteger { min: 1, max: 99 },
        ),
    ] {
        add_attribute(response, DelimiterTag::PrinterAttributes, name, value);
    }
}

fn add_job_attributes(response: &mut IppRequestResponse, state: i32) {
    add_attribute(
        response,
        DelimiterTag::JobAttributes,
        "job-id",
        IppValue::new_integer(7),
    );
    add_attribute(
        response,
        DelimiterTag::JobAttributes,
        "job-name",
        IppValue::new_name_without_language("[abcd1234] report.pdf").unwrap_or(IppValue::NoValue),
    );
    add_attribute(
        response,
        DelimiterTag::JobAttributes,
        "job-state",
        IppValue::new_enum(state).unwrap_or(IppValue::NoValue),
    );
    add_attribute(
        response,
        DelimiterTag::JobAttributes,
        "time-at-creation",
        IppValue::new_integer(1_785_833_607),
    );
}

async fn ipp_handler(body: Bytes) -> Response {
    let Ok(parsed) = IppParser::new(std::io::Cursor::new(body.to_vec())).parse() else {
        return (StatusCode::BAD_REQUEST, "parse error").into_response();
    };
    let operation = parsed.header().operation_or_status;
    let printer_uri = parsed
        .attributes()
        .first_of(DelimiterTag::OperationAttributes)
        .and_then(|group| group.get("printer-uri"))
        .and_then(|attribute| match attribute.value() {
            IppValue::Uri(uri) => Some(uri.as_str().to_string()),
            _ => None,
        })
        .unwrap_or_default();
    // 模拟「打印机已从 CUPS 移除」：对该打印机的任何操作返回 not-found。
    let gone = printer_uri.contains("/printers/GONE");
    if gone {
        let Ok(response) = IppRequestResponse::new_response(
            IppVersion::v1_1(),
            IppStatus::ClientErrorNotFound,
            parsed.header().request_id,
        ) else {
            return (StatusCode::INTERNAL_SERVER_ERROR, "build error").into_response();
        };
        return (
            [(header::CONTENT_TYPE, "application/ipp")],
            response.to_bytes(),
        )
            .into_response();
    }
    let Ok(mut response) = IppRequestResponse::new_response(
        IppVersion::v1_1(),
        IppStatus::SuccessfulOk,
        parsed.header().request_id,
    ) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "build error").into_response();
    };
    if operation == Operation::CupsGetPrinters as i16
        || operation == Operation::GetPrinterAttributes as i16
    {
        add_printer_attributes(&mut response);
    }
    if operation == Operation::PrintJob as i16 || operation == Operation::GetJobAttributes as i16 {
        add_job_attributes(&mut response, 5); // processing
    }
    if operation == Operation::GetJobs as i16 {
        // ACTIVE 队列模拟仍在处理的任务，用于验证 active 过滤发生在截断之前。
        let state = if printer_uri.contains("/printers/ACTIVE") {
            5 // processing
        } else {
            9 // completed
        };
        add_job_attributes(&mut response, state);
    }
    (
        [(header::CONTENT_TYPE, "application/ipp")],
        response.to_bytes(),
    )
        .into_response()
}

async fn serve_fake_ipp() -> Option<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(ipp_handler);
        let _ = axum::serve(listener, app).await;
    });
    Some(addr.to_string())
}

fn test_config(cups_server: &str, temp_dir: &std::path::Path) -> Config {
    Config {
        addr: std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        web_dir: temp_dir.to_path_buf(),
        token: Arc::from("test-token"),
        previous_token: None,
        read_token: None,
        cups_server: cups_server.to_string(),
        cups_scheme: "ipp".to_string(),
        max_upload_bytes: 1024 * 1024,
        max_temp_bytes: 8 * 1024 * 1024,
        conversion_timeout: Duration::from_secs(5),
        conversion_slots: 1,
        cleanup_interval: Duration::from_secs(60),
        temp_ttl: Duration::from_secs(60),
        ipp_timeout: Duration::from_secs(5),
        printer_cache_ttl: Duration::from_secs(1),
        job_cache_ttl: Duration::from_secs(1),
        idempotency_ttl: Duration::from_secs(60),
        idempotency_wait: Duration::from_secs(5),
        upload_slots: 2,
        request_timeout: Duration::from_secs(30),
        shutdown_timeout: Duration::from_secs(5),
        ready_timeout: Duration::from_secs(3),
        public_base_url: None,
    }
}

async fn test_state() -> Option<(Arc<AppState>, std::path::PathBuf)> {
    let server = serve_fake_ipp().await?;
    test_state_with(&server)
}

fn test_state_with(server: &str) -> Option<(Arc<AppState>, std::path::PathBuf)> {
    test_state_with_config(server, None)
}

fn test_state_with_config(
    server: &str,
    public_base_url: Option<&str>,
) -> Option<(Arc<AppState>, std::path::PathBuf)> {
    let temp = std::env::temp_dir().join(format!("just-print-flow-{}", crate::ids::new_id()));
    let _ = std::fs::create_dir_all(&temp);
    let _ = std::fs::write(temp.join("index.html"), "<div id=\"app\"></div>");
    let mut config = test_config(server, &temp);
    config.public_base_url = public_base_url.map(str::to_string);
    let state = AppState::new(config, temp.clone()).ok()?;
    Some((Arc::new(state), temp))
}

/// 假 IPP 服务端变体：`Print-Job` 延迟 `delay` 才响应，并统计收到的 `Print-Job`
/// 次数。用于复现「提交进行中客户端断开」与「同键并发重试」两个场景。
async fn serve_slow_fake_ipp(
    delay: Duration,
) -> Option<(String, Arc<std::sync::atomic::AtomicUsize>)> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let prints = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&prints);
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(move |body: Bytes| {
            let counter = Arc::clone(&counter);
            async move {
                if is_print_job(&body) {
                    counter.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                }
                ipp_handler(body).await
            }
        });
        let _ = axum::serve(listener, app).await;
    });
    Some((addr.to_string(), prints))
}

/// 假 IPP 服务端变体：前 `failures` 次 `Print-Job` 延迟后返回 HTTP 503，之后正常。
/// 用于验证「首次提交失败后，等待中的同键重试接管并成功」。
async fn serve_flaky_fake_ipp(
    delay: Duration,
    failures: usize,
) -> Option<(String, Arc<std::sync::atomic::AtomicUsize>)> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let prints = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&prints);
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(move |body: Bytes| {
            let counter = Arc::clone(&counter);
            async move {
                if is_print_job(&body) {
                    let attempt = counter.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    if attempt < failures {
                        return (StatusCode::SERVICE_UNAVAILABLE, "cups busy").into_response();
                    }
                }
                ipp_handler(body).await
            }
        });
        let _ = axum::serve(listener, app).await;
    });
    Some((addr.to_string(), prints))
}

fn is_print_job(body: &Bytes) -> bool {
    IppParser::new(std::io::Cursor::new(body.to_vec()))
        .parse()
        .is_ok_and(|parsed| parsed.header().operation_or_status == Operation::PrintJob as i16)
}

/// 在真实 TCP 监听上提供路由：`tower::oneshot` 无法模拟「客户端断开」。
async fn serve_router(app: axum::Router) -> Option<std::net::SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Some(addr)
}

/// 原始 HTTP/1.1 打印请求（正文与 [`print_body`] 一致，便于同键重试）。
fn raw_print_request(addr: std::net::SocketAddr, file_id: &str, key: &str) -> String {
    let body = print_body(file_id);
    format!(
        "POST /api/print HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer test-token\r\nContent-Type: application/json\r\nIdempotency-Key: {key}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// 回归：客户端在 `Print-Job` 过程中断开（页面挂久后连接失效、浏览器超时中断等），
/// 打印已完成但幂等键曾永久卡在「进行中」，后续同键重试全部 409 —— 用户观感就是
/// 「任务提交不上去」。断开后必须：任务照常完成、同键重试回放同一任务、不重复出纸。
#[tokio::test]
async fn client_disconnect_does_not_strand_idempotency_key() {
    use tokio::io::AsyncWriteExt as _;

    let Some((server, prints)) = serve_slow_fake_ipp(Duration::from_millis(1200)).await else {
        return;
    };
    let Some((state, _temp)) = test_state_with(&server) else {
        return;
    };
    let app = super::router(&state);
    let Some(addr) = serve_router(app.clone()).await else {
        return;
    };
    let file_id = upload_pdf(&app).await;

    // 发出打印请求后立刻断开（模拟浏览器在等待响应时中止请求）。
    let request = raw_print_request(addr, &file_id, "disconnect-key");
    let Ok(mut stream) = tokio::net::TcpStream::connect(addr).await else {
        return;
    };
    let _ = stream.write_all(request.as_bytes()).await;
    let _ = stream.flush().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(stream);
    // 等服务端把已经受理的 Print-Job 走完。
    tokio::time::sleep(Duration::from_millis(2000)).await;

    let (status, body, headers) = print_file(&app, &file_id, Some("disconnect-key")).await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "断线后的同键重试必须回放首次结果而不是冲突: {body}"
    );
    assert_eq!(
        headers
            .get("idempotency-replayed")
            .and_then(|value| value.to_str().ok()),
        Some("true"),
        "断线后的重试应回放同一任务"
    );
    assert!(body.contains("FAKE-7"), "应回放首次提交的任务 id: {body}");
    assert_eq!(
        prints.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "回放不得再向 CUPS 提交一次（重复出纸）"
    );
}

/// 回归：同一幂等键的并发/重试请求应等待首次提交并回放其结果，而不是立刻 409。
#[tokio::test]
async fn concurrent_same_key_request_replays_instead_of_conflict() {
    let Some((server, prints)) = serve_slow_fake_ipp(Duration::from_millis(800)).await else {
        return;
    };
    let Some((state, _temp)) = test_state_with(&server) else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;

    let first_app = app.clone();
    let first_file = file_id.clone();
    let first =
        tokio::spawn(async move { print_file(&first_app, &first_file, Some("wait-key")).await });
    tokio::time::sleep(Duration::from_millis(150)).await;

    let (second_status, second_body, second_headers) =
        print_file(&app, &file_id, Some("wait-key")).await;
    let Ok((first_status, first_body, _)) = first.await else {
        return;
    };

    assert_eq!(first_status, StatusCode::ACCEPTED, "{first_body}");
    assert_eq!(
        second_status,
        StatusCode::ACCEPTED,
        "同键重试应等待并回放，而不是 409: {second_body}"
    );
    assert_eq!(
        second_headers
            .get("idempotency-replayed")
            .and_then(|value| value.to_str().ok()),
        Some("true"),
        "等待到的响应该标记为回放"
    );
    assert!(
        second_body.contains("FAKE-7") && first_body.contains("FAKE-7"),
        "两次请求必须指向同一个 CUPS 任务: {first_body} / {second_body}"
    );
    assert_eq!(
        prints.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "同键并发只允许提交一次"
    );
}

/// 构造带 Bearer 认证的请求建造器。
fn new_request(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, "Bearer test-token")
}

/// 构造 JSON POST 请求。
fn json_post(uri: &str, body: &str) -> Option<Request<Body>> {
    new_request("POST", uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .ok()
}

async fn call(
    app: &axum::Router,
    request: Request<Body>,
) -> (StatusCode, String, axum::http::HeaderMap) {
    let response = app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {});
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await;
    let body = bytes.map_or_default(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    (status, body, headers)
}

fn multipart_pdf(filename: &str) -> (String, Vec<u8>) {
    let boundary = "probe";
    let mut payload = Vec::new();
    payload.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/pdf\r\n\r\n"
        )
        .as_bytes(),
    );
    payload.extend_from_slice(b"%PDF-1.4 minimal-but-valid");
    payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), payload)
}

async fn upload_pdf(app: &axum::Router) -> String {
    let (content_type, payload) = multipart_pdf("report.pdf");
    let Ok(request) = new_request("POST", "/api/files")
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(payload))
    else {
        return String::new();
    };
    let (status, body, _) = call(app, request).await;
    assert_eq!(status, StatusCode::CREATED, "upload failed: {body}");
    let value: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn print_body(file_id: &str) -> String {
    let mut options = BTreeMap::new();
    options.insert("sides".to_string(), "two-sided-long-edge".to_string());
    options.insert("copies".to_string(), "2".to_string());
    serde_json::json!({
        "file_id": file_id,
        "printer_id": "FAKE",
        "options": options,
    })
    .to_string()
}

async fn print_file(
    app: &axum::Router,
    file_id: &str,
    key: Option<&str>,
) -> (StatusCode, String, axum::http::HeaderMap) {
    let mut builder =
        new_request("POST", "/api/print").header(header::CONTENT_TYPE, "application/json");
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    let Ok(request) = builder.body(Body::from(print_body(file_id))) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            String::new(),
            axum::http::HeaderMap::new(),
        );
    };
    call(app, request).await
}

/// 完整打印流程：上传 → 打印 → 列表 → 详情 → 取消 → 删除。
#[tokio::test]
async fn upload_print_list_cancel_delete_flow() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);

    let file_id = upload_pdf(&app).await;

    // 提交打印（带幂等键）。
    let (status, body, headers) = print_file(&app, &file_id, Some("flow-key-1")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "print failed: {body}");
    assert!(
        headers.get("idempotency-replayed").is_none(),
        "首次提交不应回放"
    );
    let submitted: serde_json::Value =
        serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    assert_eq!(
        submitted.get("job_id").and_then(serde_json::Value::as_str),
        Some("FAKE-7")
    );
    assert_eq!(
        submitted.get("status").and_then(serde_json::Value::as_str),
        Some("printing")
    );

    // 同一幂等键重放：必须回放而不是再次提交。
    let (status, body, headers) = print_file(&app, &file_id, Some("flow-key-1")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(
        headers
            .get("idempotency-replayed")
            .and_then(|value| value.to_str().ok()),
        Some("true"),
        "重复提交必须回放首次响应"
    );

    // 任务列表：登记表 + CUPS 状态合并。
    let Ok(request) = new_request("GET", "/api/jobs").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jobs.len(), 1, "应只有 1 个任务: {body}");
    let Some(job) = jobs.first() else {
        return;
    };
    assert_eq!(
        job.get("id").and_then(serde_json::Value::as_str),
        Some("FAKE-7")
    );
    assert_eq!(
        job.get("file_name").and_then(serde_json::Value::as_str),
        Some("report.pdf")
    );
    assert_eq!(
        job.get("options")
            .and_then(|value| value.get("copies"))
            .and_then(serde_json::Value::as_str),
        Some("2")
    );

    // 单个任务查询。
    let Ok(request) = new_request("GET", "/api/jobs/FAKE-7").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 取消任务。
    let Ok(request) = new_request("DELETE", "/api/jobs/FAKE-7").body(Body::empty()) else {
        return;
    };
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let record = state.jobs.get("FAKE-7");
    assert!(
        record
            .as_ref()
            .is_some_and(|record| record.terminal_status == Some(crate::cups::JobStatus::Canceled)),
        "取消状态必须保留在应用层登记表中"
    );

    // 取消后文件允许删除。
    let Ok(request) = new_request("DELETE", &format!("/api/files/{file_id}")).body(Body::empty())
    else {
        return;
    };
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// 打印提交完成后 CUPS 已持有 spool 副本，临时文件允许删除（204）；
/// 预览可正常流式读取。
#[tokio::test]
async fn file_deletable_after_print_and_streamable_preview() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;
    let (status, body, _) = print_file(&app, &file_id, None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "print failed: {body}");

    let Ok(request) = new_request("DELETE", &format!("/api/files/{file_id}")).body(Body::empty())
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "提交完成后文件应可删除: {body}"
    );

    // 删除后预览应 404（文件已不存在）。
    let Ok(request) = new_request("GET", &format!("/api/files/{file_id}")).body(Body::empty())
    else {
        return;
    };
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// 预览可流式读取且带正确 Content-Type。
#[tokio::test]
async fn preview_streams_pdf() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;
    let Ok(request) = new_request("GET", &format!("/api/files/{file_id}")).body(Body::empty())
    else {
        return;
    };
    let (status, body, headers) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "预览应可读取");
    assert!(body.contains("%PDF-"), "预览应返回 PDF 内容: {body}");
    assert_eq!(
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("application/pdf")
    );
}

/// active=true 只返回未结束任务（假服务端 Get-Jobs 报 completed，应为空）。
#[tokio::test]
async fn active_filter_returns_only_unfinished_jobs() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;
    let (status, body, _) = print_file(&app, &file_id, None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "print failed: {body}");

    let Ok(request) = new_request("GET", "/api/jobs?active=true").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(jobs.is_empty(), "active 列表应排除已完成任务: {body}");
}

/// 取消任务后重新打印：同一 `file_id` 仍可再次提交（幂等键不同）。
#[tokio::test]
async fn reprint_after_cancel_with_new_key() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;
    let (status, body, _) = print_file(&app, &file_id, Some("key-a")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "print failed: {body}");

    let Ok(request) = new_request("DELETE", "/api/jobs/FAKE-7").body(Body::empty()) else {
        return;
    };
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // 重新打印使用新幂等键：必须再次提交成功。
    let (status, body, headers) = print_file(&app, &file_id, Some("key-b")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "reprint failed: {body}");
    assert!(
        headers.get("idempotency-replayed").is_none(),
        "新幂等键不应回放"
    );

    // 重新打印提交完成后，文件同样允许删除。
    let Ok(request) = new_request("DELETE", &format!("/api/files/{file_id}")).body(Body::empty())
    else {
        return;
    };
    let (status, _, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// 打印不存在的文件必须 404，且不产生 CUPS 任务。
#[tokio::test]
async fn print_unknown_file_returns_404() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let body = r#"{"file_id":"missing","printer_id":"FAKE"}"#;
    let Some(request) = json_post("/api/print", body) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// 上传空文件被拒（400），且不残留临时文件。
#[tokio::test]
async fn empty_upload_is_rejected() {
    let Some((state, temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    // 构造零字节正文的合法 multipart。
    let payload = "--probe\r\nContent-Disposition: form-data; name=\"file\"; filename=\"empty.pdf\"\r\nContent-Type: application/pdf\r\n\r\n\r\n--probe--\r\n"
        .as_bytes()
        .to_vec();
    let Ok(request) = new_request("POST", "/api/files")
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=probe")
        .body(Body::from(payload))
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // 临时目录不应残留上传文件。
    let leftovers: Vec<_> = std::fs::read_dir(&temp).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().contains("-upload."))
            .collect()
    });
    assert!(
        leftovers.is_empty(),
        "空上传不应残留临时文件: {leftovers:?}"
    );
}

/// 回归：PDF 直通不得占用 `LibreOffice` 转换槽。
///
/// 占满转换槽（模拟一个尚未结束的 soffice 转换）时，PDF 上传仍应秒过——
/// 它只读魔数、不启动子进程。曾经的实现让 PDF 也排进槽里，最多干等一个
/// 转换周期，表现为「上传纯 PDF 一直卡住」。
#[tokio::test]
async fn pdf_upload_does_not_wait_for_conversion_slots() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    // 测试状态只有 1 个转换槽；先占满它。
    let held = state.conversion_slots.clone().acquire_owned().await.ok();
    let app = super::router(&state);
    let outcome = tokio::time::timeout(Duration::from_secs(5), upload_pdf(&app)).await;
    drop(held);
    assert!(
        outcome.is_ok(),
        "PDF 上传不应等待 LibreOffice 转换槽（表现为上传一直卡住）"
    );
}

/// 回归：打印机已从 CUPS 移除时，任务列表必须仍能返回（该打印机的任务按
/// `已清理` 展示），而不是整表 404。
#[tokio::test]
async fn job_list_survives_printer_removed_from_cups() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    // 直接登记一个指向「已移除打印机」的任务。
    state.jobs.insert(crate::jobs::JobRecord {
        id: "GONE-12".to_string(),
        file_id: "file-gone".to_string(),
        file_name: "old.pdf".to_string(),
        printer_id: "GONE".to_string(),
        created_at_ms: 1_785_833_607_000,
        options: BTreeMap::new(),
        terminal_status: None,
    });
    let app = super::router(&state);

    let Ok(request) = new_request("GET", "/api/jobs").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "打印机被移除不应让列表失败: {body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jobs.len(), 1, "{body}");
    let Some(job) = jobs.first() else {
        return;
    };
    assert_eq!(
        job.get("id").and_then(serde_json::Value::as_str),
        Some("GONE-12")
    );
    assert!(
        job.get("status").is_some_and(serde_json::Value::is_null),
        "CUPS 已不知悉的任务状态应为 null: {body}"
    );

    // active=true 时应把它过滤掉（无法确认仍在进行）。
    let Ok(request) = new_request("GET", "/api/jobs?active=true").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(jobs.is_empty(), "active 列表不应包含已清理任务: {body}");
}

/// MCP 上传地址必须来自显式公共基地址，不能被 Host / X-Forwarded-Proto 降级。
#[tokio::test]
async fn mcp_ticket_uses_configured_public_base_url() {
    let Some(server) = serve_fake_ipp().await else {
        return;
    };
    let Some((state, _temp)) = test_state_with_config(&server, Some("https://print.example.com"))
    else {
        return;
    };
    let app = super::router(&state);
    let payload = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{",
        "\"name\":\"create_upload_ticket\",\"arguments\":{\"filename\":\"secure.pdf\"},",
        "\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",",
        "\"io.modelcontextprotocol/clientCapabilities\":{}}}}"
    );
    let Ok(request) = Request::builder()
        .uri("/mcp")
        .method("POST")
        .header(header::HOST, "attacker.example")
        .header("x-forwarded-proto", "http")
        .header("mcp-protocol-version", "2026-07-28")
        .header("x-just-print-device", "CUPS-PDF")
        .header(header::AUTHORIZATION, "Bearer test-token")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-method", "tools/call")
        .header("mcp-name", "create_upload_ticket")
        .body(Body::from(payload.to_string()))
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("https://print.example.com/uploads/"),
        "必须使用配置的 HTTPS 基地址: {body}"
    );
    assert!(
        !body.contains("attacker.example"),
        "不得信任请求 Host: {body}"
    );
    assert!(
        body.contains("--fail-with-body"),
        "生成的 curl 应使用安全失败参数: {body}"
    );
}

/// 回归：MCP `print_document` 经内部 `/api/print` 路由提交时，必须能拿到
/// `RequestId` 扩展并完成真实 IPP 提交，而不是返回空 500。
#[tokio::test]
async fn mcp_print_document_reaches_internal_api() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let Some(ticket) = state.tickets.issue("mcp-report.pdf".to_string()) else {
        return;
    };
    let app = super::router(&state);
    let pdf = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n".to_vec();
    let Ok(request) = Request::builder()
        .uri(format!("/uploads/{ticket}"))
        .method("POST")
        .body(Body::from(pdf))
    else {
        return;
    };
    let (status, upload_body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::CREATED, "{upload_body}");
    let uploaded: serde_json::Value =
        serde_json::from_str(&upload_body).unwrap_or(serde_json::Value::Null);
    let file_id = uploaded
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    assert!(!file_id.is_empty(), "票据上传应返回 file_id");

    let payload = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\
         \"name\":\"print_document\",\"arguments\":{{\"file_id\":\"{file_id}\",\"options\":{{}}}},\
         \"_meta\":{{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",\
         \"io.modelcontextprotocol/clientCapabilities\":{{}}}}}}}}"
    );
    let Ok(request) = Request::builder()
        .uri("/mcp")
        .method("POST")
        .header(header::HOST, "localhost")
        .header("mcp-protocol-version", "2026-07-28")
        .header("x-just-print-device", "FAKE")
        .header(header::AUTHORIZATION, "Bearer test-token")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("mcp-method", "tools/call")
        .header("mcp-name", "print_document")
        .body(Body::from(payload))
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("\"job_id\":\"FAKE-7\""),
        "MCP 打印应提交到假 CUPS 并返回任务: {body}"
    );
    assert!(
        !body.contains("\"error\""),
        "MCP 打印不应返回工具错误: {body}"
    );
}

/// active 过滤必须在 limit 截断前生效：较早但仍活跃的任务不能因为新历史任务
/// 占满 limit 而被漏掉（否则前端会误以为它已结束，进而停轮）。
#[tokio::test]
async fn active_filter_keeps_older_active_job_beyond_limit() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    state.jobs.insert(crate::jobs::JobRecord {
        id: "ACTIVE-7".to_string(),
        file_id: "file-active".to_string(),
        file_name: "active.pdf".to_string(),
        printer_id: "ACTIVE".to_string(),
        created_at_ms: 1_785_833_607_000,
        options: BTreeMap::new(),
        terminal_status: None,
    });
    for index in 0..10 {
        state.jobs.insert(crate::jobs::JobRecord {
            id: format!("FAKE-{}", 100 + index),
            file_id: "file-done".to_string(),
            file_name: "done.pdf".to_string(),
            printer_id: "FAKE".to_string(),
            created_at_ms: 1_785_833_607_000 + index,
            options: BTreeMap::new(),
            terminal_status: None,
        });
    }
    let app = super::router(&state);
    let Ok(request) = new_request("GET", "/api/jobs?active=true&limit=1").body(Body::empty())
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jobs.len(), 1, "应返回仍在活动的任务: {body}");
    assert_eq!(
        jobs.first().and_then(|job| job.get("id")),
        Some(&serde_json::Value::String("ACTIVE-7".to_string()))
    );
}

/// 按设备过滤必须在 limit 截断前生效：GONE 的历史任务不能挤掉 FAKE 的任务。
#[tokio::test]
async fn job_list_filters_by_printer_before_limiting() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    for (id, printer) in [("FAKE-7", "FAKE"), ("GONE-12", "GONE")] {
        state.jobs.insert(crate::jobs::JobRecord {
            id: id.to_string(),
            file_id: "file".to_string(),
            file_name: "doc.pdf".to_string(),
            printer_id: printer.to_string(),
            created_at_ms: 1_785_833_607_000,
            options: BTreeMap::new(),
            terminal_status: None,
        });
    }
    let app = super::router(&state);
    let Ok(request) = new_request("GET", "/api/jobs?printer_id=FAKE&limit=1").body(Body::empty())
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    let jobs = listed
        .get("jobs")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jobs.len(), 1, "只应返回 FAKE 的任务: {body}");
    assert_eq!(
        jobs.first().and_then(|job| job.get("id")),
        Some(&serde_json::Value::String("FAKE-7".to_string()))
    );
}

/// CUPS 清理任务历史后，应用层记录的取消状态仍可通过单任务接口读取。
#[tokio::test]
async fn cancelled_job_stays_readable_after_cups_history_is_gone() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    state.jobs.insert(crate::jobs::JobRecord {
        id: "GONE-12".to_string(),
        file_id: "file-canceled".to_string(),
        file_name: "canceled.pdf".to_string(),
        printer_id: "GONE".to_string(),
        created_at_ms: 1_785_833_607_000,
        options: BTreeMap::new(),
        terminal_status: Some(crate::cups::JobStatus::Canceled),
    });
    let app = super::router(&state);
    let Ok(request) = new_request("GET", "/api/jobs/GONE-12").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let job: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    assert_eq!(
        job.get("status").and_then(serde_json::Value::as_str),
        Some("canceled"),
        "{body}"
    );
    assert_eq!(
        job.get("file_id").and_then(serde_json::Value::as_str),
        Some("file-canceled")
    );
}

/// 回归：纯任务号在唯一命中时应能解析（前端重打/取消只用展示 id）。
#[tokio::test]
async fn bare_job_number_resolves_when_unique() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;
    let (status, body, _) = print_file(&app, &file_id, None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "print failed: {body}");

    let Ok(request) = new_request("GET", "/api/jobs/7").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::OK, "唯一任务号应可解析: {body}");
    let job: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
    assert_eq!(
        job.get("id").and_then(serde_json::Value::as_str),
        Some("FAKE-7")
    );
}

/// 回归：任务号在多台打印机上重复时必须 400 提示使用完整 id。
#[tokio::test]
async fn ambiguous_job_number_is_rejected() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    for printer in ["FAKE", "GONE"] {
        state.jobs.insert(crate::jobs::JobRecord {
            id: format!("{printer}-12"),
            file_id: "file".to_string(),
            file_name: "dup.pdf".to_string(),
            printer_id: printer.to_string(),
            created_at_ms: 1_785_833_607_000,
            options: BTreeMap::new(),
            terminal_status: None,
        });
    }
    let app = super::router(&state);
    let Ok(request) = new_request("GET", "/api/jobs/12").body(Body::empty()) else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("多台打印机"), "应提示使用完整 id: {body}");
}

/// 回归：上传途中客户端断开时，临时目录不得留下未登记的半成品——它们既不在
/// `FileStore` 里（TTL 清理看不到），也没有请求来收尾，会一直占着磁盘。
#[tokio::test]
async fn interrupted_upload_leaves_no_temp_files() {
    use tokio::io::AsyncWriteExt as _;

    let Some((state, temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let Some(addr) = serve_router(app.clone()).await else {
        return;
    };

    // 声明 200000 字节正文却只发送一小段，然后在服务端等待正文时断开连接。
    let (content_type, _payload) = multipart_pdf("report.pdf");
    let head = format!(
        "POST /api/files HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer test-token\r\nContent-Type: {content_type}\r\nContent-Length: 200000\r\n\r\n"
    );
    let partial = concat!(
        "--probe\r\n",
        "Content-Disposition: form-data; name=\"file\"; filename=\"report.pdf\"\r\n",
        "Content-Type: application/pdf\r\n\r\n",
        "%PDF-1.4 partial-upload"
    );
    let Ok(mut stream) = tokio::net::TcpStream::connect(addr).await else {
        return;
    };
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(partial.as_bytes()).await;
    let _ = stream.flush().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(stream);
    tokio::time::sleep(Duration::from_millis(400)).await;

    let leftovers: Vec<_> = std::fs::read_dir(&temp).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .filter(|name| name.to_string_lossy().contains("-upload."))
            .collect()
    });
    assert!(
        leftovers.is_empty(),
        "中断的上传不应残留临时文件: {leftovers:?}"
    );
}

/// 回归：首次提交失败（CUPS 拒绝）后，等待中的同键重试必须接管并成功——这正是
/// 用户点「重试提交」的路径；旧行为只会一直返回 409，用户永远提交不上去。
#[tokio::test]
async fn waiting_retry_takes_over_when_first_submission_fails() {
    let Some((server, prints)) = serve_flaky_fake_ipp(Duration::from_millis(600), 1).await else {
        return;
    };
    let Some((state, _temp)) = test_state_with(&server) else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;

    let first_app = app.clone();
    let first_file = file_id.clone();
    let first =
        tokio::spawn(
            async move { print_file(&first_app, &first_file, Some("takeover-key")).await },
        );
    // 首次提交仍在途（延迟后失败）时发出同键重试：它应等待并接管。
    tokio::time::sleep(Duration::from_millis(150)).await;
    let (status, body, _) = print_file(&app, &file_id, Some("takeover-key")).await;
    let Ok((first_status, first_body, _)) = first.await else {
        return;
    };

    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "首次失败后等待中的同键重试应接管并成功: {body}"
    );
    assert!(
        first_status.is_server_error(),
        "首次提交应当失败，才能验证接管: {first_status} {first_body}"
    );
    assert_eq!(
        prints.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "第一次失败 + 重试接管成功，共两次 Print-Job"
    );
    assert!(
        body.contains("FAKE-7"),
        "接管成功后应返回 CUPS 任务 id: {body}"
    );
}

/// 指定文件大小的 PDF multipart 正文（内容为魔数加空格填充）。
fn multipart_pdf_sized(filename: &str, size: usize) -> (String, Vec<u8>) {
    let boundary = "probe";
    let mut content = b"%PDF-1.4".to_vec();
    content.resize(size, b' ');
    let mut payload = Vec::with_capacity(size + 256);
    payload.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/pdf\r\n\r\n"
        )
        .as_bytes(),
    );
    payload.extend_from_slice(&content);
    payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), payload)
}

/// 回归：`/api/files` 的正文上限必须给 multipart 包装留余量，否则大小恰好等于
/// `JUST_PRINT_MAX_UPLOAD_BYTES` 的文件会因多出几百字节的字段头被 413 拒绝
/// （与 `GET /api/formats` 承诺的「单文件上限」不符）。
#[tokio::test]
async fn upload_at_exact_size_limit_is_accepted() {
    let Some((state, _temp)) = test_state().await else {
        return;
    };
    let app = super::router(&state);
    let limit = state.config.max_upload_bytes;

    let (content_type, payload) = multipart_pdf_sized("exact.pdf", limit);
    let Ok(request) = new_request("POST", "/api/files")
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(payload))
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "恰好等于上限的文件应被接受: {body}"
    );

    // 多一个字节就超限：由 write_field 逐字节统计后拒绝。
    let (content_type, payload) = multipart_pdf_sized("over.pdf", limit + 1);
    let Ok(request) = new_request("POST", "/api/files")
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(payload))
    else {
        return;
    };
    let (status, body, _) = call(&app, request).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
}

/// 假 IPP 服务端变体：`Print-Job` 已经受理（记录 `job-name`）却回 HTTP 500，
/// 随后的第一次 `Get-Jobs` 也失败。用于复现「提交结果未知 + 对账查询失败」。
async fn serve_lost_response_fake_ipp() -> Option<(String, Arc<std::sync::atomic::AtomicUsize>)> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let prints = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&prints);
    let job_name = Arc::new(Mutex::new(String::new()));
    let get_jobs = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(move |body: Bytes| {
            let counter = Arc::clone(&counter);
            let job_name = Arc::clone(&job_name);
            let get_jobs = Arc::clone(&get_jobs);
            async move {
                let Ok(parsed) = IppParser::new(std::io::Cursor::new(body.to_vec())).parse() else {
                    return (StatusCode::BAD_REQUEST, "parse error").into_response();
                };
                let operation = parsed.header().operation_or_status;
                if operation == Operation::PrintJob as i16 {
                    counter.fetch_add(1, Ordering::SeqCst);
                    let name = [
                        DelimiterTag::OperationAttributes,
                        DelimiterTag::JobAttributes,
                    ]
                    .into_iter()
                    .filter_map(|tag| parsed.attributes().first_of(tag))
                    .filter_map(|group| group.get("job-name"))
                    .find_map(|attribute| match attribute.value() {
                        IppValue::NameWithoutLanguage(item) => Some(item.to_string()),
                        IppValue::TextWithoutLanguage(item) => Some(item.to_string()),
                        _ => None,
                    });
                    if let (Some(name), Ok(mut slot)) = (name, job_name.lock()) {
                        *slot = name;
                    }
                    // CUPS 已经建好任务，只是响应没送到客户端。
                    return (StatusCode::INTERNAL_SERVER_ERROR, "lost response").into_response();
                }
                if operation == Operation::GetJobs as i16 {
                    if get_jobs.fetch_add(1, Ordering::SeqCst) == 0 {
                        return (StatusCode::SERVICE_UNAVAILABLE, "cups busy").into_response();
                    }
                    let name = match job_name.lock() {
                        Ok(slot) => slot.clone(),
                        Err(_) => String::new(),
                    };
                    let Ok(mut response) = IppRequestResponse::new_response(
                        IppVersion::v1_1(),
                        IppStatus::SuccessfulOk,
                        parsed.header().request_id,
                    ) else {
                        return (StatusCode::INTERNAL_SERVER_ERROR, "build error").into_response();
                    };
                    for (attribute, value) in [
                        ("job-id", IppValue::new_integer(7)),
                        (
                            "job-name",
                            IppValue::new_name_without_language(&name).unwrap_or(IppValue::NoValue),
                        ),
                        (
                            "job-state",
                            IppValue::new_enum(5).unwrap_or(IppValue::NoValue),
                        ),
                        ("time-at-creation", IppValue::new_integer(1_785_833_607)),
                    ] {
                        add_attribute(&mut response, DelimiterTag::JobAttributes, attribute, value);
                    }
                    return (
                        [(header::CONTENT_TYPE, "application/ipp")],
                        response.to_bytes(),
                    )
                        .into_response();
                }
                ipp_handler(body).await
            }
        });
        let _ = axum::serve(listener, app).await;
    });
    Some((addr.to_string(), prints))
}

/// 回归：`Print-Job` 的响应丢失、随后的对账查询也失败时，幂等键不得被放弃——
/// 否则同键重试会再次提交、重复出纸。重试必须先按旧标记对账，找回首次的任务。
#[tokio::test]
async fn lost_response_with_failed_reconcile_does_not_resubmit() {
    let Some((server, prints)) = serve_lost_response_fake_ipp().await else {
        return;
    };
    let Some((state, _temp)) = test_state_with(&server) else {
        return;
    };
    let app = super::router(&state);
    let file_id = upload_pdf(&app).await;

    let (status, body, _) = print_file(&app, &file_id, Some("lost-key")).await;
    assert_eq!(
        status,
        StatusCode::BAD_GATEWAY,
        "响应丢失且对账失败时应报 502: {body}"
    );

    let (status, body, _) = print_file(&app, &file_id, Some("lost-key")).await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "同键重试应通过对账找回首次任务: {body}"
    );
    assert!(body.contains("FAKE-7"), "应返回首次提交的任务: {body}");
    assert_eq!(
        prints.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "对账找回后不得再次提交（重复出纸）"
    );
}
