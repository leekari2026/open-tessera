use thiserror::Error;

#[derive(Debug, Error)]
pub enum TesseraError {
    #[error("驱动错误: {0}")]
    Driver(String),
    #[error("连接错误: {0}")]
    Connection(String),
    #[error("SQL 错误: {0}")]
    Sql(String),
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("序列化错误: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("未找到驱动: {0}")]
    DriverNotFound(String),
    #[error("暂不支持: {0}")]
    Unsupported(String),
    #[error("导入失败: {0}")]
    Import(String),
}

pub type Result<T> = std::result::Result<T, TesseraError>;
