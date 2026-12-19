//! Bearer 令牌中间件：多令牌（完整 / 只读 / 轮换）常量时间比较、失败限流与审计日志。

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Json;
use axum::extract::{ConnectInfo, Extension, Request, State};
use axum::http::Method;
use axum::http::header::AUTHORIZATION;
use axum::middleware::Next;
use axum::response::Response;
use serde::Serialize;
use subtle::ConstantTimeEq;

use crate::api::middleware::{RequestId, route_label};
use crate::config::Config;
use crate::error::AppError;
use crate::state::AppState;

/// 令牌权限范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
    /// 完整权限（主令牌与轮换期内的上一个令牌）。
    Full,
    /// 仅允许 `/api` 的读取方法。
    Read,
}

/// `GET /api/auth` 的响应。
#[derive(Debug, Serialize)]
pub struct AuthScopeResponse {
    /// 当前请求所用令牌的范围。
    pub scope: TokenScope,
}

/// 返回当前已认证令牌的权限范围。
pub async fn scope(Extension(scope): Extension<TokenScope>) -> Json<AuthScopeResponse> {
    Json(AuthScopeResponse { scope })
}

/// `/api` 鉴权：完整令牌放行；只读令牌只允许 `GET`/`HEAD`。
pub async fn require_auth(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    authorize(state, request, next, false).await
}

/// `/mcp` 鉴权：必须使用完整权限令牌。
pub async fn require_full_auth(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Result<Response, AppError> {
    authorize(state, request, next, true).await
}

async fn authorize(
    state: Arc<AppState>,
    mut request: Request,
    next: Next,
    require_full: bool,
) -> Result<Response, AppError> {
    let provided = bearer_token(&request);
    let scope = provided.and_then(|token| token_scope(&state.config, token));
    let allowed = match scope {
        Some(TokenScope::Full) => true,
        Some(TokenScope::Read) => !require_full && is_read_method(request.method()),
        None => false,
    };
    if allowed {
        if let Some(scope) = scope {
            state.auth_throttle.reset(remote_ip(&request));
            request.extensions_mut().insert(scope);
        }
        return Ok(next.run(request).await);
    }

    let route = route_label(&request);
    let remote = remote_ip(&request);
    if scope == Some(TokenScope::Read) {
        state
            .metrics
            .inc("authz_failures", &[("route", route.as_str())]);
        tracing::warn!(
            request_id = request_id(&request),
            method = %request.method(),
            route = %route,
            remote = ?remote,
            "访问令牌权限不足"
        );
        return Err(AppError::Forbidden);
    }

    let decision = state.auth_throttle.record_failure(remote);
    let reason = if decision.limited {
        "rate_limited"
    } else if provided.is_none() {
        "missing"
    } else {
        "invalid"
    };
    state.metrics.inc(
        "auth_failures",
        &[("route", route.as_str()), ("reason", reason)],
    );
    if decision.limited {
        if decision.newly_limited {
            tracing::warn!(
                request_id = request_id(&request),
                method = %request.method(),
                route = %route,
                remote = ?remote,
                retry_after_secs = decision.retry_after_secs,
                "认证失败次数过多，已临时限流"
            );
        }
        return Err(AppError::TooManyRequests(decision.retry_after_secs));
    }
    tracing::warn!(
        request_id = request_id(&request),
        method = %request.method(),
        route = %route,
        remote = ?remote,
        reason,
        "认证失败"
    );
    Err(AppError::Unauthorized)
}

fn token_scope(config: &Config, provided: &str) -> Option<TokenScope> {
    let mut full = token_matches(config.token.as_ref(), provided);
    if let Some(previous) = config.previous_token.as_deref() {
        full |= token_matches(previous, provided);
    }
    let read = config
        .read_token
        .as_deref()
        .is_some_and(|read| token_matches(read, provided));
    if full {
        Some(TokenScope::Full)
    } else if read {
        Some(TokenScope::Read)
    } else {
        None
    }
}

fn token_matches(expected: &str, provided: &str) -> bool {
    let expected = expected.as_bytes();
    let provided = provided.as_bytes();
    expected.len() == provided.len() && bool::from(expected.ct_eq(provided))
}

fn is_read_method(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

fn remote_ip(request: &Request) -> Option<IpAddr> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
}

fn request_id(request: &Request) -> &str {
    request
        .extensions()
        .get::<RequestId>()
        .map_or("-", RequestId::as_str)
}

/// 从 `Authorization` 头中提取 Bearer 令牌。
fn bearer_token(request: &Request) -> Option<&str> {
    let value = request.headers().get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
        Some(token)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{TokenScope, token_scope};
    use crate::config::Config;

    fn config() -> Config {
        Config {
            addr: "127.0.0.1:8080"
                .parse()
                .unwrap_or_else(|_| std::net::SocketAddr::from(([127, 0, 0, 1], 8080))),
            web_dir: std::path::PathBuf::from("/tmp"),
            token: Arc::from("a".repeat(32)),
            previous_token: Some(Arc::from("b".repeat(32))),
            read_token: Some(Arc::from("c".repeat(32))),
            cups_server: "127.0.0.1:631".to_string(),
            cups_scheme: "ipp".to_string(),
            max_upload_bytes: 1024,
            max_temp_bytes: 1024,
            conversion_timeout: std::time::Duration::from_secs(1),
            conversion_slots: 1,
            cleanup_interval: std::time::Duration::from_secs(1),
            temp_ttl: std::time::Duration::from_secs(1),
            ipp_timeout: std::time::Duration::from_secs(1),
            printer_cache_ttl: std::time::Duration::from_secs(1),
            job_cache_ttl: std::time::Duration::from_secs(1),
            idempotency_ttl: std::time::Duration::from_secs(60),
            idempotency_wait: std::time::Duration::from_secs(1),
            upload_slots: 1,
            request_timeout: std::time::Duration::from_secs(30),
            shutdown_timeout: std::time::Duration::from_secs(5),
            ready_timeout: std::time::Duration::from_secs(3),
            public_base_url: None,
        }
    }

    #[test]
    fn resolves_full_previous_and_read_tokens() {
        let config = config();
        let primary = "a".repeat(32);
        let previous = "b".repeat(32);
        let read = "c".repeat(32);
        assert_eq!(token_scope(&config, &primary), Some(TokenScope::Full));
        assert_eq!(token_scope(&config, &previous), Some(TokenScope::Full));
        assert_eq!(token_scope(&config, &read), Some(TokenScope::Read));
        assert_eq!(token_scope(&config, &"d".repeat(32)), None);
    }

    #[test]
    fn bearer_parser_is_case_insensitive_and_ignores_empty_tokens() {
        use axum::body::Body;
        use axum::http::Request;

        let parse = |value: &'static str| {
            let request = Request::builder()
                .uri("/api")
                .header("authorization", value)
                .body(Body::empty())
                .unwrap_or_else(|_| Request::new(Body::empty()));
            super::bearer_token(&request).map(str::to_string)
        };
        assert_eq!(parse("Bearer token"), Some("token".to_string()));
        assert_eq!(parse("bearer token"), Some("token".to_string()));
        assert_eq!(parse("BEARER   token  "), Some("token".to_string()));
        assert_eq!(parse("Bearer "), None);
        assert_eq!(parse("Basic token"), None);
    }
}
