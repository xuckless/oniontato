//! The one error type of the server. It becomes the protocol's `Error`; internal causes stay in the log.

use oniontato_policy::PolicyError;
use oniontato_protocol::{self as protocol, ErrorCode};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Something the client may be told. `message` is plain English and never holds a secret.
    #[error("{message}")]
    Api {
        code: ErrorCode,
        message: String,
        setting: String,
        retry_after_ms: i64,
    },
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("internal error: {0}")]
    Internal(String),
    /// The database couldn't be opened or updated; the words are for whoever runs the server.
    #[error("{0}")]
    Schema(#[from] oniontato_schema::Error),
}

impl Error {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Api {
            code,
            message: message.into(),
            setting: String::new(),
            retry_after_ms: 0,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadRequest, message)
    }

    pub fn unauthenticated(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthenticated, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Forbidden, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, message)
    }

    pub fn expired(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Expired, message)
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::TooLarge, message)
    }

    pub fn quota(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Quota, message)
    }

    pub fn bad_signature(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::BadSignature, message)
    }

    /// An org setting forbids it.
    pub fn policy(setting: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Api {
            code: ErrorCode::Policy,
            message: message.into(),
            setting: setting.into(),
            retry_after_ms: 0,
        }
    }

    pub fn rate_limited(retry_after_ms: i64) -> Self {
        Self::Api {
            code: ErrorCode::RateLimited,
            message: "Too many requests. Try again later.".into(),
            setting: String::new(),
            retry_after_ms,
        }
    }

    pub fn internal(cause: impl std::fmt::Display) -> Self {
        Self::Internal(cause.to_string())
    }

    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Api { code, .. } => *code,
            _ => ErrorCode::Internal,
        }
    }

    /// What the client is sent.
    pub fn to_wire(&self) -> protocol::Error {
        match self {
            Self::Api {
                code,
                message,
                setting,
                retry_after_ms,
            } => protocol::Error {
                code: *code as i32,
                message: message.clone(),
                setting: setting.clone(),
                retry_after_ms: *retry_after_ms,
            },
            _ => protocol::Error {
                code: ErrorCode::Internal as i32,
                message: "The server had a problem.".into(),
                ..Default::default()
            },
        }
    }
}

impl From<Error> for protocol::Error {
    fn from(error: Error) -> Self {
        error.to_wire()
    }
}

impl From<PolicyError> for Error {
    fn from(error: PolicyError) -> Self {
        Self::Api {
            code: ErrorCode::BadRequest,
            message: error.to_string(),
            setting: error.key().to_owned(),
            retry_after_ms: 0,
        }
    }
}

impl From<prost::DecodeError> for Error {
    fn from(_: prost::DecodeError) -> Self {
        Self::bad_request("The message could not be read.")
    }
}
