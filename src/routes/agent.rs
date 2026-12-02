use crate::error::AppError;
use crate::services::agent_proxy::stream_agent_completion;
use crate::services::ai_proxy::ChatMessage;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct AgentChatStreamRequest {
    pub messages: Vec<ChatMessage>,
}

async fn agent_chat_stream(
    State(state): State<AppState>,
    Json(payload): Json<AgentChatStreamRequest>,
) -> Result<Response, AppError> {
    let body = stream_agent_completion(&state.http, &state.config, payload.messages).await?;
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
    Router::new().route("/agent/chat/stream", post(agent_chat_stream))
}
