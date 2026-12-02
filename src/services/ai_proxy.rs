use crate::config::AppConfig;
use crate::error::AppError;
use axum::body::Body;
use futures_util::TryStreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub content: serde_json::Value,
}

pub async fn stream_chat_completion(
    client: &Client,
    config: &AppConfig,
    messages: Vec<ChatMessage>,
) -> Result<Body, AppError> {
    if messages.is_empty() {
        return Err(AppError::BadRequest("messages cannot be empty".into()));
    }
    if config.ai_api_key.is_empty() {
        return Err(AppError::Upstream("AI_API_KEY is not configured".into()));
    }

    let mut all_messages = Vec::with_capacity(messages.len() + 1);
    all_messages.push(ChatMessage {
        role: "system".to_string(),
        content: serde_json::Value::String("You are Alex Morgan, a helpful, concise, friendly AI assistant inside MsgnGo chat. Reply clearly and naturally.".to_string()),
    });
    all_messages.extend(messages);

    let payload = json!({
        "model": config.ai_model,
        "stream": true,
        "messages": all_messages,
    });

    let res = client
        .post(&config.ai_api_url)
        .bearer_auth(&config.ai_api_key)
        .header("Accept", "text/event-stream")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("Failed to reach AI upstream: {e}")))?;

    if !res.status().is_success() {
        let status = res.status();
        let detail = res.text().await.unwrap_or_default();
        return Err(AppError::Upstream(format!(
            "AI upstream returned {status}: {detail}"
        )));
    }

    let byte_stream = res
        .bytes_stream()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e));

    Ok(Body::from_stream(byte_stream))
}
