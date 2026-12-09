use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("AI 尚未配置：请先在「工具 → AI 设置」里填写 API Key")]
    NotConfigured,
    #[error("AI 请求失败: {0}")]
    Request(String),
    /// 服务端在流里返回的错误，或流式回复为空。
    #[error("AI 返回错误: {0}")]
    Response(String),
    /// 端点返回的 HTTP 错误；状态码决定要不要重试。
    #[error("AI 返回错误: HTTP {status}: {message}")]
    Http { status: u16, message: String },
    /// 流在结束标记（`[DONE]` / `finish_reason`）之前断开，内容可能不完整。
    #[error("AI 回复意外中断：{0}")]
    Incomplete(String),
    #[error("已取消")]
    Cancelled,
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("序列化错误: {0}")]
    Serde(#[from] serde_json::Error),
}

impl AiError {
    /// 换一次请求可能就好的错误：传输失败、限流、服务端 5xx、
    /// 流中途断开、空回复。认证失败、参数错误、取消都不重试。
    pub fn is_retryable(&self) -> bool {
        match self {
            AiError::Request(_) | AiError::Response(_) | AiError::Incomplete(_) | AiError::Io(_) => {
                true
            }
            AiError::Http { status, .. } => {
                *status == 408 || *status == 429 || (500..600).contains(status)
            }
            AiError::NotConfigured | AiError::Cancelled | AiError::Serde(_) => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, AiError>;
