use crate::config::AppConfig;
use crate::error::AppError;
use crate::services::ai_proxy::ChatMessage;
use axum::body::Body;
use futures_util::TryStreamExt;
use reqwest::Client;
use serde_json::json;

pub async fn stream_agent_completion(
    client: &Client,
    config: &AppConfig,
    messages: Vec<ChatMessage>,
) -> Result<Body, AppError> {
    if messages.is_empty() {
        return Err(AppError::BadRequest("messages cannot be empty".into()));
    }

    let payload = json!({
        "messages": messages,
    });

    let res = client
        .post(&config.opencode_agent_url)
        .header("Accept", "text/event-stream")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("Failed to reach OpenCode agent: {e}")))?;

    if !res.status().is_success() {
        let status = res.status();
        let detail = res.text().await.unwrap_or_default();
        return Err(AppError::Upstream(format!(
            "OpenCode agent returned {status}: {detail}"
        )));
    }

    let byte_stream = res
        .bytes_stream()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e));

    Ok(Body::from_stream(byte_stream))
}
