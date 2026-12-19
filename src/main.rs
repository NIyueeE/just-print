//! Just Print — 基于 Rust + Preact 构建的打印机 Web 服务容器。
//!
//! 容器是唯一交付形态：后端提供 `Web API` 与静态前端，镜像内置 `LibreOffice`
//! 用于文档转 `PDF`，打印任务通过标准 IPP 直接提交给容器内 `CUPS` 排队与执行。

mod api;
mod auth_throttle;
mod config;
mod conversion;
mod cups;
mod error;
mod idempotency;
mod ids;
mod jobs;
mod mcp;
mod metrics;
mod state;
mod store;
mod tickets;

use std::future::IntoFuture;
use std::process::ExitCode;
use std::sync::Arc;

use tokio::signal;
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::state::{AppState, TempDir};

/// 程序入口：初始化配置、存储与后台清理任务后启动 HTTP 服务。
#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("just-print failed to start: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    init_tracing();
    let config = Config::from_env()?;
    let temp_dir = TempDir::prepare()?;
    let state = Arc::new(AppState::new(config.clone(), temp_dir.root)?);
    refresh_gauges(&state);

    let cleanup_state = Arc::clone(&state);
    let cleanup_interval = config.cleanup_interval;
    let temp_ttl = config.temp_ttl;
    let _cleanup = tokio::spawn(async move {
        loop {
            tokio::time::sleep(cleanup_interval).await;
            let removed = cleanup_state.files.cleanup(temp_ttl);
            // 被中断的上传（客户端断开 / 请求超时）会留下未登记的半成品与
            // LibreOffice 配置目录，上面按登记的清理看不到它们，这里兜底回收。
            let orphans = cleanup_state
                .files
                .cleanup_orphans(&cleanup_state.temp_dir, temp_ttl);
            cleanup_state.idempotency.prune();
            cleanup_state.jobs.prune();
            refresh_gauges(&cleanup_state);
            if removed > 0 || orphans > 0 {
                info!(removed, orphans, "临时文件清理完成");
            }
        }
    });

    let app = api::router(&state);
    let listener = tokio::net::TcpListener::bind(config.addr).await?;
    info!(
        addr = %config.addr,
        web_dir = %config.web_dir.display(),
        cups_server = %config.cups_server,
        "just-print 已启动"
    );
    // 收到停止信号后给在途连接一个上限：慢速上传或长期保持的连接不能让进程
    // 无限等待，否则编排系统会直接 SIGKILL，连下面的打印收尾都来不及执行。
    let (signal_tx, signal_rx) = tokio::sync::watch::channel(false);
    let mut graceful_rx = signal_rx.clone();
    let graceful = async move {
        let _ = graceful_rx.wait_for(|stopping| *stopping).await;
    };
    let mut deadline_rx = signal_rx;
    let mut server = std::pin::pin!(
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>()
        )
        .with_graceful_shutdown(graceful)
        .into_future()
    );
    let signal_task = tokio::spawn(async move {
        shutdown_signal().await;
        let _ = signal_tx.send(true);
    });
    let mut shutdown_deadline: Option<tokio::time::Instant> = None;
    let serve_result = tokio::select! {
        result = &mut server => result,
        () = async {
            let _ = deadline_rx.wait_for(|stopping| *stopping).await;
        } => {
            let started = tokio::time::Instant::now();
            let total = state.config.shutdown_timeout;
            shutdown_deadline = Some(started + total);
            // 总预算对半分：给慢连接一个上限，同时保证仍能把时间留给打印收尾。
            let http_budget = total / 2;
            if let Ok(result) = tokio::time::timeout(http_budget, &mut server).await {
                result
            } else {
                tracing::warn!(
                    timeout_secs = http_budget.as_secs(),
                    "等待 HTTP 连接关闭超时，强制关闭剩余连接"
                );
                Ok(())
            }
        }
    };
    signal_task.abort();

    // HTTP 请求已停止；等待客户端断开后仍在提交的打印任务完成对账，避免
    // 容器滚动更新时留下结果未知的物理打印。总停机预算与 HTTP 阶段共享。
    state.print_tasks.close();
    let drain_budget = shutdown_deadline.map_or(state.config.shutdown_timeout, |deadline| {
        deadline.saturating_duration_since(tokio::time::Instant::now())
    });
    if drain_budget.is_zero() {
        tracing::warn!(
            timeout_secs = state.config.shutdown_timeout.as_secs(),
            "停机预算已用完，跳过打印收尾等待"
        );
    } else if tokio::time::timeout(drain_budget, state.print_tasks.wait())
        .await
        .is_err()
    {
        tracing::warn!(
            timeout_secs = state.config.shutdown_timeout.as_secs(),
            "等待在途打印提交超时，仍有任务未结束"
        );
    } else {
        info!("在途打印提交已全部结束");
    }
    serve_result?;
    Ok(())
}

/// 刷新与运行期状态相关的仪表指标。
fn refresh_gauges(state: &AppState) {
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
}

/// 等待 SIGINT / SIGTERM（容器停止信号），随后优雅退出。
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        let result = signal::unix::signal(signal::unix::SignalKind::terminate());
        let Ok(mut terminate) = result else {
            return;
        };
        let _ = terminate.recv().await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
