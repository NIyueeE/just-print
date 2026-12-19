//! 健康检查、就绪探针与 Prometheus 指标端点。

use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::state::AppState;

/// 就绪检查结果缓存时长。
const READY_CACHE_TTL: Duration = Duration::from_secs(1);

/// `/readyz` 的短 TTL 缓存；未认证探针不能每次直达 CUPS。
#[derive(Debug)]
pub struct ReadinessCache {
    cached: Mutex<Option<(Instant, bool)>>,
}

impl ReadinessCache {
    /// 构造空缓存。
    #[must_use]
    pub fn new() -> Self {
        Self {
            cached: Mutex::new(None),
        }
    }

    fn get(&self, now: Instant) -> Option<bool> {
        let cached = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cached.and_then(|(checked_at, ready)| {
            (now.saturating_duration_since(checked_at) < READY_CACHE_TTL).then_some(ready)
        })
    }

    fn set(&self, ready: bool, now: Instant) {
        let mut cached = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *cached = Some((now, ready));
    }
}

impl Default for ReadinessCache {
    fn default() -> Self {
        Self::new()
    }
}

/// 存活探针：进程能响应即返回 `ok`（不依赖 CUPS）。
pub async fn healthz() -> &'static str {
    "ok"
}

/// 就绪探针：确认 CUPS 能在探针预算内响应 IPP 请求。
pub async fn readyz(state: Arc<AppState>) -> Response {
    if let Some(ready) = state.readiness_cache.get(Instant::now()) {
        state.metrics.inc("readiness_cache_hits", &[]);
        return readiness_response(ready);
    }
    let ready = match tokio::time::timeout(state.config.ready_timeout, state.cups.ready()).await {
        Ok(Ok(())) => {
            state.metrics.inc("readiness_checks", &[("outcome", "ok")]);
            true
        }
        Ok(Err(error)) => {
            state
                .metrics
                .inc("readiness_checks", &[("outcome", "error")]);
            tracing::warn!(error = %error, "就绪探针失败");
            false
        }
        Err(_) => {
            state
                .metrics
                .inc("readiness_checks", &[("outcome", "timeout")]);
            tracing::warn!(
                timeout_secs = state.config.ready_timeout.as_secs(),
                "就绪探针超时"
            );
            false
        }
    };
    state.readiness_cache.set(ready, Instant::now());
    readiness_response(ready)
}

fn readiness_response(ready: bool) -> Response {
    if ready {
        (StatusCode::OK, "ready").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "cups unavailable").into_response()
    }
}

/// Prometheus 文本格式指标。
pub async fn metrics(State(state): State<Arc<AppState>>) -> Response {
    state.metrics.set_gauge(
        "uploaded_files",
        &[],
        i64::try_from(state.files.len()).unwrap_or(i64::MAX),
    );
    state.metrics.set_gauge(
        "uploaded_bytes",
        &[],
        i64::try_from(state.files.total_bytes()).unwrap_or(i64::MAX),
    );
    state.metrics.set_gauge(
        "registered_jobs",
        &[],
        i64::try_from(state.jobs.len()).unwrap_or(i64::MAX),
    );
    state.metrics.set_gauge(
        "idempotency_entries",
        &[],
        i64::try_from(state.idempotency.len()).unwrap_or(i64::MAX),
    );
    state.metrics.set_gauge(
        "active_tickets",
        &[],
        i64::try_from(state.tickets.len()).unwrap_or(i64::MAX),
    );
    state.metrics.set_gauge(
        "in_flight_print_tasks",
        &[],
        i64::try_from(state.print_tasks.len()).unwrap_or(i64::MAX),
    );
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        state.metrics.render(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::ReadinessCache;

    #[test]
    fn caches_readiness_for_one_second() {
        let cache = ReadinessCache::new();
        let now = Instant::now();
        assert_eq!(cache.get(now), None);
        cache.set(true, now);
        assert_eq!(cache.get(now + Duration::from_millis(500)), Some(true));
        assert_eq!(cache.get(now + Duration::from_secs(2)), None);
    }
}
