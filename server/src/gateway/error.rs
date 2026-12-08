use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use desk_model::Error;
use desk_wire::{ErrorDto, ErrorKind};

/// REST error: an HTTP status plus the same `ErrorDto` body the desktop app uses.
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub ErrorDto);

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self(
            StatusCode::BAD_REQUEST,
            ErrorDto {
                kind: ErrorKind::Rejected,
                message: message.into(),
                code: None,
                retry_after_ms: None,
            },
        )
    }
}

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        let status = match &e {
            Error::Rejected { .. } | Error::Decode(_) => StatusCode::BAD_REQUEST,
            Error::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Error::Timeout => StatusCode::GATEWAY_TIMEOUT,
            Error::NotOnboarded => StatusCode::NOT_FOUND,
            Error::Auth(_) => StatusCode::UNAUTHORIZED,
            Error::GeoBlocked => StatusCode::FORBIDDEN,
            _ => StatusCode::BAD_GATEWAY,
        };
        if status.is_server_error() {
            tracing::warn!(error = %e, "upstream request failed");
        }
        Self(status, e.into())
    }
}

/// Bad or missing query parameters: same `ErrorDto` body as every other REST error.
impl From<QueryRejection> for ApiError {
    fn from(e: QueryRejection) -> Self {
        Self::bad_request(e.body_text())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}
