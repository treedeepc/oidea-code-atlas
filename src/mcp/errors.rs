//! Stable MCP failures; the SDK marks a failed tool call as an error.
use openidea_plugin::Error;

pub(super) type Result<T> = std::result::Result<T, McpError>;

#[derive(Debug)]
pub(super) struct McpError {
    pub code: &'static str,
    pub message: String,
}
impl McpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl From<Error> for McpError {
    fn from(error: Error) -> Self {
        let code = match &error {
            Error::Denied(_) => "PERMISSION_DENIED",
            Error::NotFound(_) => "NOT_FOUND",
            Error::Stale => "STALE_SOURCE",
            Error::Invalid(_) => "INVALID_REQUEST",
            Error::Cancelled => "CANCELLED",
            Error::Failed(_) => "HOST_ERROR",
        };
        Self::new(code, error.to_string())
    }
}
impl From<McpError> for Error {
    fn from(error: McpError) -> Self {
        Error::Failed(format!("{}: {}", error.code, error.message))
    }
}
