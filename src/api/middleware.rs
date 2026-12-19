//! 横切中间件：请求 id 与追踪 span、指标采集、请求超时。

use std::sync::Arc;

use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderName, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
use tracing::Instrument;
use uuid::Uuid;

use crate::error::AppError;
use crate::metrics::Metrics;
use crate::state::AppState;

/// 请求 id 扩展；处理函数可读取以写入审计日志。
#[derive(Debug, Clone)]
pub struct RequestId(pub Arc<str>);

impl RequestId {
    /// 以字符串形式返回请求 id。
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 为每个请求生成/透传 `x-request-id`，并建立带该 id 的追踪 span。
pub async fn request_context(mut request: Request, next: Next) -> Response {
    let id = incoming_request_id(&request).unwrap_or_else(|| Uuid::new_v4().simple().to_string());
    let id: Arc<str> = Arc::from(id);
    request.extensions_mut().insert(RequestId(Arc::clone(&id)));
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let span = tracing::info_span!(
        "http_request",
        request_id = %id,
        method = %method,
        path = %path
    );
    let mut response = next.run(request).instrument(span).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static("x-request-id"), value);
    }
    response
}

fn incoming_request_id(request: &Request) -> Option<String> {
    let value = request.headers().get("x-request-id")?.to_str().ok()?;
    let valid = !value.is_empty()
        && value.len() <= 128
        && value.chars().all(|ch| !ch.is_control() && ch != '"');
    valid.then(|| value.to_string())
}

/// 采集 HTTP 请求计数与耗时（按方法、路由模板、状态码）。
pub async fn track(State(state): State<Arc<AppState>>, request: Request, next: Next) -> Response {
    let method = method_label(request.method());
    let route = route_label(&request);
    let started = std::time::Instant::now();
    state.metrics.begin_request();
    // 守卫保证处理函数 panic 时也归还计数，否则 in_flight 仪表会永久偏高。
    let in_flight = InFlight(&state.metrics);
    let response = next.run(request).await;
    drop(in_flight);
    let status = response.status().as_u16().to_string();
    state.metrics.inc(
        "http_requests",
        &[("method", method), ("route", &route), ("status", &status)],
    );
    state.metrics.observe(
        "request_duration",
        &[("route", &route)],
        started.elapsed().as_secs_f64(),
    );
    response
}

/// 路由标签：命中路由时用路由模板，未命中时归并成固定标签。
///
/// 静态文件与 `/api` 下的未知路径都不会落到具名路由上。它们的标签必须固定：
/// 按原始路径打标签的话，任何人都能靠随机路径在指标注册表里造出无限多条
/// 时间序列（每条还带 11 个直方图桶），直到进程内存耗尽。
pub(crate) fn route_label(request: &Request) -> String {
    if let Some(path) = request.extensions().get::<MatchedPath>() {
        return path.as_str().to_string();
    }
    let path = request.uri().path();
    if path == "/api" || path.starts_with("/api/") {
        "/api/*".to_string()
    } else {
        "/*".to_string()
    }
}

/// 方法标签只取常见方法，其余归为 `other`（自定义方法名同样会撑爆指标）。
fn method_label(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        _ => "other",
    }
}

/// 正在处理的请求计数守卫。
struct InFlight<'a>(&'a Metrics);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.end_request();
    }
}

/// 请求级超时；超时返回 `504 gateway_timeout`。
pub async fn timeout(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    tokio::time::timeout(state.config.request_timeout, next.run(request))
        .await
        .map_err(|_| AppError::GatewayTimeout("请求处理超时".to_string()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::{HeaderValue, Method};

    use super::{incoming_request_id, method_label, route_label};

    fn request(uri: &str) -> Request {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .unwrap_or_else(|_| Request::new(Body::empty()))
    }

    #[test]
    fn unmatched_paths_share_two_route_labels() {
        assert_eq!(route_label(&request("/assets/one.js")), "/*");
        assert_eq!(route_label(&request("/assets/two.js")), "/*");
        assert_eq!(route_label(&request("/api/does-not-exist")), "/api/*");
        assert_eq!(route_label(&request("/api")), "/api/*");
        assert_eq!(route_label(&request("/apiary")), "/*");
    }

    #[test]
    fn unknown_methods_collapse_into_other() {
        assert_eq!(method_label(&Method::GET), "GET");
        assert_eq!(method_label(&Method::DELETE), "DELETE");
        let custom = Method::from_bytes(b"PROPFIND").unwrap_or(Method::GET);
        assert_eq!(method_label(&custom), "other");
    }

    #[test]
    fn request_id_header_is_validated() {
        let with_id = |value: &'static str| {
            let mut request = request("/healthz");
            request
                .headers_mut()
                .insert("x-request-id", HeaderValue::from_static(value));
            incoming_request_id(&request)
        };
        assert_eq!(with_id("probe-1").as_deref(), Some("probe-1"));
        assert_eq!(with_id(""), None);
        assert_eq!(with_id("bad\"id"), None);

        let Ok(long) = HeaderValue::from_str(&"x".repeat(129)) else {
            return;
        };
        let mut request = request("/healthz");
        request.headers_mut().insert("x-request-id", long);
        assert_eq!(incoming_request_id(&request), None);
    }
}
