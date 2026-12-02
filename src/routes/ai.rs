use crate::error::AppError;
use crate::services::ai_proxy::{stream_chat_completion, ChatMessage};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct AiChatStreamRequest {
    pub messages: Vec<ChatMessage>,
}

async fn chat_stream(
    State(state): State<AppState>,
    Json(payload): Json<AiChatStreamRequest>,
) -> Result<Response, AppError> {
    let body = stream_chat_completion(&state.http, &state.config, payload.messages).await?;
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    Ok(response)
}

pub fn router() -> Router<AppState> {
    Router::new().route("/ai/chat/stream", post(chat_stream))
}
