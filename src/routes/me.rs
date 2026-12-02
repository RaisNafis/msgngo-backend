use crate::error::AppError;
use crate::middleware::auth::AuthUser;
use crate::realtime::{serialize_event, ProfileUpdatedData};
use crate::services::auth_service::{get_me, list_users, update_me, UpdateMeInput, UserProfile};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

#[derive(Serialize)]
struct PendingNotificationItem {
    id: String,
    from_guid: String,
    sender_name: String,
    preview: String,
    time: String,
}

#[derive(Serialize)]
struct PendingNotificationsResponse {
    connected: bool,
    items: Vec<PendingNotificationItem>,
}

#[derive(Serialize)]
struct BackgroundDeliveredEvent {
    to_guid: uuid::Uuid,
    client_msg_id: Option<String>,
}

#[derive(Serialize)]
struct MeResponse {
    user: UserProfile,
}

#[derive(Serialize)]
struct UsersDirectoryResponse {
    users: Vec<UserProfile>,
}

async fn handle_get_me(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<MeResponse>, AppError> {
    let user = get_me(&state, auth.guid).await?;
    Ok(Json(MeResponse { user }))
}

async fn handle_update_me(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<UpdateMeInput>,
) -> Result<Json<MeResponse>, AppError> {
    let user = update_me(&state, auth.guid, payload).await?;
    if let Some(msg) = serialize_event("profile_updated", ProfileUpdatedData { user: user.clone() })
    {
        state.realtime.send_to_user(auth.guid, msg);
    }
    if let Some(peer_msg) = serialize_event("peer_updated", ProfileUpdatedData { user: user.clone() })
    {
        state.realtime.broadcast_all(peer_msg);
    }
    Ok(Json(MeResponse { user }))
}

async fn handle_list_users(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<UsersDirectoryResponse>, AppError> {
    let users = list_users(&state).await?;
    Ok(Json(UsersDirectoryResponse { users }))
}

async fn handle_pending_notifications(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<PendingNotificationsResponse>, AppError> {
    let connected = state.realtime.is_user_connected(auth.guid);
    let raw_list = state.realtime.peek_pending(auth.guid);
    let mut items = Vec::new();
    for (idx, raw) in raw_list.iter().enumerate() {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
            let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if msg_type != "chat_message" && msg_type != "chat_media" {
                continue;
            }
            let from_guid = val
                .get("from_guid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if from_guid.is_empty() || from_guid == auth.guid.to_string() {
                continue;
            }
            let sender_name = val
                .get("sender_name")
                .and_then(|v| v.as_str())
                .unwrap_or("New Message")
                .to_string();
            let time = val
                .get("time")
                .and_then(|v| v.as_str())
                .unwrap_or("now")
                .to_string();
            let preview = if msg_type == "chat_media" {
                let caption = val.get("caption").and_then(|v| v.as_str()).unwrap_or("").trim();
                if caption.is_empty() {
                    "Sent a photo".to_string()
                } else {
                    format!("Photo: {caption}")
                }
            } else {
                val.get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            let id = val
                .get("client_msg_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("{from_guid}:{time}:{idx}"));
            if !connected && state.realtime.mark_delivery_ack_sent(&id) {
                if let Ok(sender_uuid) = uuid::Uuid::parse_str(&from_guid) {
                    let client_msg_id = val
                        .get("client_msg_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    if let Some(ack_evt) = serialize_event(
                        "message_delivered",
                        BackgroundDeliveredEvent {
                            to_guid: auth.guid,
                            client_msg_id,
                        },
                    ) {
                        state.realtime.deliver_or_queue(sender_uuid, ack_evt);
                    }
                }
            }
            items.push(PendingNotificationItem {
                id,
                from_guid,
                sender_name,
                preview,
                time,
            });
        }
    }
    Ok(Json(PendingNotificationsResponse { connected, items }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me", get(handle_get_me).patch(handle_update_me))
        .route("/users", get(handle_list_users))
        .route("/notifications/pending", get(handle_pending_notifications))
}
