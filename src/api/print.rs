//! 提交打印任务（标准 `Idempotency-Key` 语义）。

use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use ipp::attribute::IppAttribute;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::middleware::RequestId;
use crate::cups::{
    CupsError, JobInfo, JobStatus, PrinterInfo, PrinterStateView, encode_job_attributes,
};
use crate::error::AppError;
use crate::idempotency::{Begin, IdempotencyStore, validate_key};
use crate::jobs::{JobRecord, now_ms};
use crate::state::AppState;
use crate::store::FileGuard;

/// 打印请求。
#[derive(Debug, Deserialize)]
pub struct PrintRequest {
    /// 已上传文件 id。
    pub file_id: String,
    /// 目标 CUPS 打印机名。
    pub printer_id: String,
    /// 标准 IPP job 模板选项（可选，键/值必须来自打印机选项目录）。
    #[serde(default)]
    pub options: std::collections::BTreeMap<String, String>,
}

/// 打印提交响应。
#[derive(Debug, Clone, Serialize)]
pub struct PrintResponse {
    /// 应用层任务 id：`<printer>-<job-id>`。
    pub job_id: String,
    /// 目标打印机名。
    pub printer_id: String,
    /// 提交后的任务状态。
    pub status: JobStatus,
    /// 创建时间（Unix 毫秒）。
    pub created_at_ms: u64,
    /// 原始文件名。
    pub file_name: String,
}

/// 提交任务给 CUPS；带 `Idempotency-Key` 时保证同一键只产生一个任务。
///
/// 真正的提交在独立任务（[`run_submission`]）里执行：客户端断开——页面挂久后
/// 连接失效、浏览器超时中断、用户关掉标签页——只会丢弃等待，不会取消已经受理的
/// `Print-Job`。否则幂等键会永久停在「进行中」，之后所有同键重试都被 409 拒绝，
/// 用户看到的就是「任务提交不上去」，尽管打印其实已经成功。
pub async fn submit(
    State(state): State<Arc<AppState>>,
    Extension(request_id): Extension<RequestId>,
    headers: HeaderMap,
    body: Result<Json<PrintRequest>, JsonRejection>,
) -> Result<Response, AppError> {
    let Json(request) = body.map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            AppError::PayloadTooLarge
        } else {
            AppError::BadRequest(format!("JSON 解析失败: {}", error.body_text()))
        }
    })?;

    let key = match headers.get("idempotency-key") {
        Some(value) => {
            let value = value
                .to_str()
                .map_err(|_| AppError::BadRequest("Idempotency-Key 不是合法字符串".to_string()))?;
            validate_key(value).map_err(AppError::BadRequest)?;
            Some(value.to_string())
        }
        None => None,
    };

    let options_json = serde_json::to_string(&request.options)
        .map_err(|error| AppError::Internal(format!("序列化选项失败: {error}")))?;
    let fingerprint = format!("{}|{}|{options_json}", request.file_id, request.printer_id);

    // 同键同负载的重复请求等在途请求的结果：成功回放（不重复出纸），失败接管重试；
    // 上一次尝试结果未知时拿到 `resume` 标记，先对账再决定是否提交。
    let (token, resume) = match key.as_deref() {
        Some(key) => match state
            .idempotency
            .begin_or_wait(key, &fingerprint, state.config.idempotency_wait)
            .await
        {
            Begin::Fresh { token } => (Some(token), None),
            Begin::Uncertain { token, resume } => (Some(token), Some(resume)),
            Begin::Replay(value) => {
                state.metrics.inc("print_jobs", &[("outcome", "replayed")]);
                return Ok(replayed(value));
            }
            Begin::Conflict => {
                return Err(AppError::IdempotencyConflict(
                    "Idempotency-Key 已用于不同的请求".to_string(),
                ));
            }
            Begin::InProgress => {
                return Err(AppError::IdempotencyConflict(
                    "相同 Idempotency-Key 的请求仍在处理中，请稍后重试".to_string(),
                ));
            }
        },
        None => (None, None),
    };

    let task = state.print_tasks.spawn(run_submission(
        Arc::clone(&state),
        request,
        key,
        fingerprint,
        token,
        resume,
        request_id,
    ));
    match task.await {
        Ok(Ok(response)) => Ok((StatusCode::ACCEPTED, Json(response)).into_response()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(AppError::Internal("打印任务执行中断".to_string())),
    }
}

/// 执行一次打印提交；生命周期与客户端连接无关（由 [`submit`] 派生为独立任务）。
async fn run_submission(
    state: Arc<AppState>,
    request: PrintRequest,
    key: Option<String>,
    fingerprint: String,
    token: Option<String>,
    resume: Option<String>,
    request_id: RequestId,
) -> Result<PrintResponse, AppError> {
    // 兜底：任务被 panic 或运行时关闭打断时，不留下永远「进行中」的幂等键。
    let mut pending = PendingKey {
        store: &state.idempotency,
        attempt: key.clone().zip(token.clone()),
        outcome: match resume.as_deref() {
            Some(marker) => Outcome::Uncertain(marker.to_string()),
            None => Outcome::Confirmed,
        },
    };

    // 接管结果未知的键：先按旧标记对账，确认 CUPS 里没有对应任务才提交。
    if let Some(marker) = resume.as_deref() {
        match reconcile(&state, &request, marker).await {
            Reconcile::Found(response) => {
                complete(&state, key.as_deref(), &fingerprint, &response)?;
                return Ok(response);
            }
            Reconcile::Absent => pending.outcome = Outcome::Confirmed,
            Reconcile::Unknown => {
                return Err(AppError::ServiceUnavailable(
                    "无法确认上一次提交是否已被 CUPS 受理，请稍后重试".to_string(),
                ));
            }
        }
    }

    // 提交前的检查不会在 CUPS 里留下任务，失败时由兜底守卫直接放弃幂等键。
    let prepared = prepare(&state, &request, token.as_deref()).await?;

    // 从这里开始 CUPS 可能已经受理：即使任务被 panic 或运行时关闭打断，兜底
    // 守卫也只能把键退回「结果未知」，让同键重试先对账而不是再次提交。
    if let Some(token) = token.as_deref() {
        pending.outcome = Outcome::Uncertain(token.to_string());
    }
    let submitted = state
        .cups
        .submit(
            &prepared.printer,
            prepared.file.path(),
            &prepared.title,
            prepared.attributes,
        )
        .await;
    state.metrics.inc(
        "ipp_requests",
        &[
            ("operation", "print-job"),
            ("outcome", if submitted.is_ok() { "ok" } else { "error" }),
        ],
    );
    let job = match submitted {
        Ok(job) => job,
        Err(error) => {
            let error = match error {
                // 快照里还有这台打印机、提交时 CUPS 却说找不到：按打印机不存在处理。
                CupsError::NotFound => AppError::PrinterNotFound,
                other => AppError::from(other),
            };
            // CUPS 明确拒绝且原因是打印机不存在/已停止/不接收任务时，缓存快照
            // 已经过期：立即丢弃，下一次请求拿到真实状态，而不是再撞 10 秒旧快照。
            if matches!(
                error,
                AppError::PrinterNotFound | AppError::PrinterUnavailable(_)
            ) {
                state.cups.invalidate_printers().await;
            }
            // 只有「CUPS 可能已受理、只是结果没拿到」的错误才需要对账；CUPS 明确
            // 拒绝（状态码、参数错误、打印机不存在）时任务一定没有创建。
            let Some(token) = token.as_deref().filter(|_| is_uncertain(&error)) else {
                pending.outcome = Outcome::Confirmed;
                return Err(error);
            };
            match reconcile(&state, &request, token).await {
                Reconcile::Found(response) => {
                    // 对账找回了任务：按找回的结果完成本次提交。
                    complete(&state, key.as_deref(), &fingerprint, &response)?;
                    return Ok(response);
                }
                Reconcile::Absent => {
                    pending.outcome = Outcome::Confirmed;
                    return Err(error);
                }
                // 查询本身也失败：不能放弃幂等键，否则同键重试会重复出纸。
                Reconcile::Unknown => return Err(error),
            }
        }
    };
    let response = accepted(
        &state,
        &request,
        &prepared.printer.name,
        prepared.file_name,
        &job,
        &request_id,
    );
    complete(&state, key.as_deref(), &fingerprint, &response)?;
    Ok(response)
}

/// 本次尝试在 CUPS 侧的结果是否确定。
enum Outcome {
    /// 确认 CUPS 里没有本次键对应的任务：兜底清理可以放弃幂等键。
    Confirmed,
    /// 可能有任务：兜底清理把键退回「结果未知」，并记住这个 `job-name` 标记。
    Uncertain(String),
}

/// 幂等键兜底守卫：任务提前结束（panic / 运行时关闭）时释放本次尝试占用的
/// 「进行中」条目，让同键重试可以接管，而不是被永久拒绝。释放带 `token`，
/// 因此不会误删已经接管的新尝试；提交成功后条目已是「已完成」，同样不受影响。
struct PendingKey<'a> {
    store: &'a IdempotencyStore,
    attempt: Option<(String, String)>,
    outcome: Outcome,
}

impl Drop for PendingKey<'_> {
    fn drop(&mut self) {
        let Some((key, token)) = self.attempt.take() else {
            return;
        };
        match std::mem::replace(&mut self.outcome, Outcome::Confirmed) {
            Outcome::Confirmed => self.store.abort(&key, &token),
            Outcome::Uncertain(marker) => self.store.mark_uncertain(&key, &token, &marker),
        }
    }
}

/// 提交前的准备：解析打印机、编码选项、取得文件引用与写入 `job-name` 的标题。
/// 这些步骤不会在 CUPS 里留下任务。
struct Prepared {
    printer: PrinterInfo,
    attributes: Vec<IppAttribute>,
    file: FileGuard,
    file_name: String,
    title: String,
}

async fn prepare(
    state: &Arc<AppState>,
    request: &PrintRequest,
    token: Option<&str>,
) -> Result<Prepared, AppError> {
    let printer = state
        .cups
        .find_printer(&request.printer_id)
        .await
        .map_err(AppError::from)?
        .ok_or(AppError::PrinterNotFound)?;
    if !printer.accepting_jobs || printer.state == PrinterStateView::Stopped {
        return Err(AppError::PrinterUnavailable(format!(
            "打印机 {} 当前不接受任务",
            printer.display_name
        )));
    }

    let attributes = encode_job_attributes(&printer.options, &request.options)
        .map_err(|error| AppError::InvalidControls(error.to_string()))?;
    let file = state
        .files
        .guard(&request.file_id)
        .ok_or(AppError::FileNotFound)?;
    let file_name = file.name().to_string();
    // 标记放在最前面，保证长文件名被截断到 255 字节后仍可用于对账。
    let title = match token {
        Some(token) => format!("[{}] {file_name}", token_suffix(token)),
        None => file_name.clone(),
    };

    Ok(Prepared {
        printer,
        attributes,
        file,
        file_name,
        title,
    })
}

/// 登记任务元数据并构造成功响应。
fn accepted(
    state: &AppState,
    request: &PrintRequest,
    printer: &str,
    file_name: String,
    job: &JobInfo,
    request_id: &RequestId,
) -> PrintResponse {
    let created_at_ms = if job.created_at_ms == 0 {
        now_ms()
    } else {
        job.created_at_ms
    };
    state.jobs.insert(JobRecord {
        id: job.id(),
        file_id: request.file_id.clone(),
        file_name: file_name.clone(),
        printer_id: printer.to_string(),
        created_at_ms,
        options: request.options.clone(),
        terminal_status: None,
    });
    state.metrics.inc("print_jobs", &[("outcome", "submitted")]);
    tracing::info!(
        request_id = %request_id.as_str(),
        job_id = %job.id(),
        printer = %printer,
        // 文件名来自上传请求：用 Debug 记录，避免换行等控制字符伪造日志行。
        file = ?file_name,
        options = ?request.options,
        "打印任务已提交"
    );
    PrintResponse {
        job_id: job.id(),
        printer_id: printer.to_string(),
        status: job.status,
        created_at_ms,
        file_name,
    }
}

/// 把成功响应写入幂等键，供同键重试回放。
fn complete(
    state: &AppState,
    key: Option<&str>,
    fingerprint: &str,
    response: &PrintResponse,
) -> Result<(), AppError> {
    let Some(key) = key else {
        return Ok(());
    };
    let value = serde_json::to_value(response)
        .map_err(|error| AppError::Internal(format!("序列化响应失败: {error}")))?;
    state.idempotency.complete(key, fingerprint, value);
    Ok(())
}

/// 错误是否意味着「CUPS 可能已受理、只是结果没拿到」。
///
/// 超时与连接失败不用说；`BadGateway` 覆盖响应被截断、无法解析，以及
/// `Print-Job` 成功却缺少 `job-id`——这些情况下任务都可能已经创建。
fn is_uncertain(error: &AppError) -> bool {
    matches!(
        error,
        AppError::GatewayTimeout(_) | AppError::ServiceUnavailable(_) | AppError::BadGateway(_)
    )
}

/// 对账结果。
enum Reconcile {
    /// CUPS 中找到了带标记的任务。
    Found(PrintResponse),
    /// CUPS 明确没有带标记的任务：可以放弃幂等键。
    Absent,
    /// 查询本身失败，无法判断：不能放弃幂等键。
    Unknown,
}

/// 提交结果未知后，按写入 `job-name` 的标记在 CUPS 中找回已创建的任务。
async fn reconcile(state: &Arc<AppState>, request: &PrintRequest, token: &str) -> Reconcile {
    let marker = format!("[{}]", token_suffix(token));
    let jobs = match state.cups.list_jobs(&request.printer_id).await {
        Ok(jobs) => jobs,
        Err(error) => {
            // CUPS 过载时 Print-Job 与 Get-Jobs 会一起失败：这正是最需要保留
            // 幂等键的场景，放弃它会让同键重试重复出纸。
            tracing::warn!(printer = %request.printer_id, %error, "提交结果未知，且对账查询失败");
            return Reconcile::Unknown;
        }
    };
    let Some(job) = jobs.into_iter().find(|job| {
        job.name
            .as_deref()
            .is_some_and(|name| name.starts_with(&marker))
    }) else {
        return Reconcile::Absent;
    };
    let created_at_ms = if job.created_at_ms == 0 {
        now_ms()
    } else {
        job.created_at_ms
    };
    let file_name = state
        .files
        .name(&request.file_id)
        .unwrap_or_else(|| "document.pdf".to_string());
    state.jobs.insert(JobRecord {
        id: job.id(),
        file_id: request.file_id.clone(),
        file_name: file_name.clone(),
        printer_id: request.printer_id.clone(),
        created_at_ms,
        options: request.options.clone(),
        terminal_status: None,
    });
    state
        .metrics
        .inc("print_jobs", &[("outcome", "reconciled")]);
    tracing::warn!(job_id = %job.id(), "提交响应丢失，已通过 job-name 对账找回任务");
    Reconcile::Found(PrintResponse {
        job_id: job.id(),
        printer_id: request.printer_id.clone(),
        status: job.status,
        created_at_ms,
        file_name,
    })
}

fn replayed(value: Value) -> Response {
    (
        StatusCode::ACCEPTED,
        [(
            HeaderName::from_static("idempotency-replayed"),
            "true".to_string(),
        )],
        Json(value),
    )
        .into_response()
}

fn token_suffix(token: &str) -> &str {
    token.get(..8).unwrap_or(token)
}

#[cfg(test)]
mod tests {
    use super::token_suffix;

    #[test]
    fn token_suffix_is_bounded() {
        assert_eq!(token_suffix("0123456789abcdef"), "01234567");
        assert_eq!(token_suffix("abc"), "abc");
    }
}
