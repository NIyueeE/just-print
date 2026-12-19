//! 认证失败限流：按来源 IP 在固定窗口内累计失败次数。
//!
//! 只有认证失败的请求会被计数；合法令牌不受此前失败影响。达到上限后的
//! 失败请求返回 `429` 与 `Retry-After`，并在窗口结束后自动恢复。

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 每个窗口内允许的认证失败次数。
pub const MAX_FAILURES_PER_WINDOW: u32 = 20;
/// 认证失败计数窗口。
pub const FAILURE_WINDOW: Duration = Duration::from_secs(60);
/// 内存中跟踪的来源数量上限。
const MAX_TRACKED_CLIENTS: usize = 1024;

/// 一次认证失败的处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailureDecision {
    /// 该请求是否应返回 `429`。
    pub limited: bool,
    /// 是否刚好跨过限流阈值（用于只记录一次告警）。
    pub newly_limited: bool,
    /// `Retry-After` 建议秒数（未限流时为 0）。
    pub retry_after_secs: u64,
}

#[derive(Debug, Clone, Copy)]
struct AttemptWindow {
    failures: u32,
    started: Instant,
}

/// 认证失败限流器。
#[derive(Debug)]
pub struct AuthThrottle {
    inner: Mutex<HashMap<Option<IpAddr>, AttemptWindow>>,
    max_failures: u32,
    window: Duration,
    max_tracked: usize,
}

impl AuthThrottle {
    /// 按默认阈值构造限流器。
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(MAX_FAILURES_PER_WINDOW, FAILURE_WINDOW, MAX_TRACKED_CLIENTS)
    }

    /// 按自定义阈值构造限流器。
    #[must_use]
    pub fn with_limits(max_failures: u32, window: Duration, max_tracked: usize) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            max_failures,
            window,
            max_tracked: max_tracked.max(1),
        }
    }

    /// 记录一次失败并判断是否进入限流；无连接来源信息的请求共享一个键。
    pub fn record_failure(&self, client: Option<IpAddr>) -> FailureDecision {
        let now = Instant::now();
        let mut entries = self.lock();
        if entries.len() >= self.max_tracked && !entries.contains_key(&client) {
            entries.retain(|_, entry| now.saturating_duration_since(entry.started) < self.window);
            if entries.len() >= self.max_tracked
                && let Some(oldest) = entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.started)
                    .map(|(key, _)| *key)
            {
                entries.remove(&oldest);
            }
        }
        let entry = entries.entry(client).or_insert(AttemptWindow {
            failures: 0,
            started: now,
        });
        if now.saturating_duration_since(entry.started) >= self.window {
            entry.failures = 0;
            entry.started = now;
        }
        let was_limited = entry.failures > self.max_failures;
        entry.failures = entry.failures.saturating_add(1);
        let limited = entry.failures > self.max_failures;
        if !limited {
            return FailureDecision {
                limited: false,
                newly_limited: false,
                retry_after_secs: 0,
            };
        }
        let remaining = self
            .window
            .saturating_sub(now.saturating_duration_since(entry.started));
        FailureDecision {
            limited: true,
            newly_limited: !was_limited,
            retry_after_secs: remaining.as_secs().max(1),
        }
    }

    /// 认证成功时清掉该来源的累计失败。
    pub fn reset(&self, client: Option<IpAddr>) {
        self.lock().remove(&client);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Option<IpAddr>, AttemptWindow>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Default for AuthThrottle {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;

    use super::AuthThrottle;

    #[test]
    fn limits_repeated_failures_and_resets_on_success() {
        let throttle = AuthThrottle::with_limits(2, Duration::from_secs(60), 4);
        let client = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(!throttle.record_failure(client).limited);
        assert!(!throttle.record_failure(client).limited);
        let limited = throttle.record_failure(client);
        assert!(limited.limited);
        assert!(limited.newly_limited);
        assert!(limited.retry_after_secs > 0);
        assert!(!throttle.record_failure(client).newly_limited);

        throttle.reset(client);
        assert!(!throttle.record_failure(client).limited);
    }

    #[test]
    fn keeps_tracked_sources_bounded() {
        let throttle = AuthThrottle::with_limits(1, Duration::from_secs(60), 2);
        for octet in 1..=10 {
            let client = Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, octet)));
            assert!(!throttle.record_failure(client).limited);
        }
        assert!(throttle.lock().len() <= 2);
    }
}
