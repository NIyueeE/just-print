//! 统一 Web API 错误类型与 HTTP 响应。

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use thiserror::Error;

/// 业务 API 错误；`IntoResponse` 输出统一的 JSON 错误信封。
#[derive(Debug, Error)]
pub enum AppError {
    /// 缺少或错误的 `Bearer` 令牌。
    #[error("未提供或错误的访问令牌")]
    Unauthorized,
    /// 令牌有效，但没有该操作的权限（例如只读令牌执行写操作）。
    #[error("当前访问令牌没有执行该操作的权限")]
    Forbidden,
    /// 认证失败次数过多，暂时限流。
    #[error("认证失败次数过多，请 {0} 秒后重试")]
    TooManyRequests(u64),
    /// 请求体/参数不合法。
    #[error("{0}")]
    BadRequest(String),
    /// 文件不存在或已失效。
    #[error("文件不存在或已失效，服务可能已重启，请重新上传")]
    FileNotFound,
    /// 任务不存在或已被 CUPS 清理。
    #[error("任务不存在或已失效（可能已被 CUPS 清理）")]
    JobNotFound,
    /// 上传票据无效、已过期或已被使用。
    #[error("上传票据无效、已过期或已被使用")]
    InvalidTicket,
    /// 请求的 API 接口不存在。
    #[error("接口不存在")]
    NotFound,
    /// 打印机不存在。
    #[error("打印机不存在或已移除")]
    PrinterNotFound,
    /// 打印机存在但当前不可用。
    #[error("{0}")]
    PrinterUnavailable(String),
    /// 控制参数不是能力查询返回的合法值。
    #[error("控制参数不合法: {0}")]
    InvalidControls(String),
    /// 上传格式不在支持列表。
    #[error("上传格式不支持: {0}")]
    UnsupportedMediaType(String),
    /// 上传超过大小限制。
    #[error("请求体过大")]
    PayloadTooLarge,
    /// `LibreOffice` 转换失败。
    #[error("文档转换失败: {0}")]
    ConversionFailed(String),
    /// 资源当前状态与请求冲突（如文件正在打印）。
    #[error("{0}")]
    Conflict(String),
    /// 幂等键被并发请求占用或与既有请求冲突。
    #[error("{0}")]
    IdempotencyConflict(String),
    /// 服务暂时不可用（CUPS 不可达等）。
    #[error("{0}")]
    ServiceUnavailable(String),
    /// 上游超时（CUPS 无响应）。
    #[error("{0}")]
    GatewayTimeout(String),
    /// 上游返回了无法处理的响应。
    #[error("{0}")]
    BadGateway(String),
    /// 内部错误。
    #[error("内部错误: {0}")]
    Internal(String),
}

impl From<crate::cups::CupsError> for AppError {
    fn from(error: crate::cups::CupsError) -> Self {
        use crate::cups::CupsError;
        match error {
            CupsError::Unavailable(message) => {
                Self::ServiceUnavailable(format!("CUPS 不可用: {message}"))
            }
            CupsError::Timeout => Self::GatewayTimeout("CUPS 响应超时".to_string()),
            CupsError::NotFound => Self::NotFound,
            CupsError::Invalid(message) => Self::BadRequest(message),
            CupsError::Conflict(message) => Self::Conflict(message),
            CupsError::PrinterUnavailable(message) => Self::PrinterUnavailable(message),
            CupsError::Protocol(message) => Self::BadGateway(format!("CUPS 响应异常: {message}")),
        }
    }
}

impl AppError {
    /// 错误对应的 HTTP 状态码。
    fn status(&self) -> StatusCode {
        match self {
            Self::Unauthorized | Self::InvalidTicket => StatusCode::UNAUTHORIZED,
            Self::Forbidden => StatusCode::FORBIDDEN,
            Self::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            Self::BadRequest(_) | Self::InvalidControls(_) => StatusCode::BAD_REQUEST,
            Self::FileNotFound | Self::JobNotFound | Self::PrinterNotFound | Self::NotFound => {
                StatusCode::NOT_FOUND
            }
            Self::PrinterUnavailable(_) | Self::Conflict(_) | Self::IdempotencyConflict(_) => {
                StatusCode::CONFLICT
            }
            Self::UnsupportedMediaType(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::ConversionFailed(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::GatewayTimeout(_) => StatusCode::GATEWAY_TIMEOUT,
            Self::BadGateway(_) => StatusCode::BAD_GATEWAY,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// 稳定的机器可读错误码。
    fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::TooManyRequests(_) => "too_many_requests",
            Self::InvalidTicket => "invalid_ticket",
            Self::BadRequest(_) => "bad_request",
            Self::FileNotFound | Self::JobNotFound | Self::PrinterNotFound | Self::NotFound => {
                "not_found"
            }
            Self::PrinterUnavailable(_) => "printer_unavailable",
            Self::InvalidControls(_) => "invalid_controls",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
            Self::PayloadTooLarge => "payload_too_large",
            Self::ConversionFailed(_) => "conversion_failed",
            Self::Conflict(_) => "conflict",
            Self::IdempotencyConflict(_) => "idempotency_conflict",
            Self::ServiceUnavailable(_) => "service_unavailable",
            Self::GatewayTimeout(_) => "gateway_timeout",
            Self::BadGateway(_) => "bad_gateway",
            Self::Internal(_) => "internal",
        }
    }

    /// 建议客户端重试的秒数；仅对瞬态错误返回。
    fn retry_after(&self) -> Option<u64> {
        match self {
            Self::ServiceUnavailable(_)
            | Self::GatewayTimeout(_)
            | Self::IdempotencyConflict(_) => Some(1),
            Self::TooManyRequests(seconds) => Some(*seconds),
            _ => None,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let retry_after = self.retry_after();
        let body = json!({ "error": { "code": self.code(), "message": self.to_string() } });
        let mut response = (status, Json(body)).into_response();
        if matches!(self, Self::Unauthorized)
            && let Ok(value) = HeaderValue::from_str("Bearer")
        {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, value);
        }
        if let Some(seconds) = retry_after
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}
