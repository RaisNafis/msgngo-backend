use crate::error::AppError;
use crate::middleware::auth::verify_session_token;
use crate::realtime::serialize_event;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct WsAuthQuery {
    token: String,
}

#[derive(Deserialize)]
struct WsInboundMessage {
    #[serde(rename = "type")]
    msg_type: String,
    to_guid: Option<Uuid>,
    client_msg_id: Option<String>,
    text: Option<String>,
    time: Option<String>,
    date_iso: Option<String>,
    sender_name: Option<String>,
    sender_handle: Option<String>,
}

#[derive(Serialize)]
struct ChatMessageEvent {
    from_guid: Uuid,
    to_guid: Uuid,
    client_msg_id: Option<String>,
    text: String,
    time: String,
    date_iso: String,
    sender_name: String,
    sender_handle: String,
}

#[derive(Serialize)]
struct MessageDeliveredEvent {
    to_guid: Uuid,
    client_msg_id: Option<String>,
}

#[derive(Serialize)]
struct MessageReadEvent {
    from_guid: Uuid,
}

async fn handle_ws_upgrade(
    ws: WebSocketUpgrade,
    Query(query): Query<WsAuthQuery>,
    State(state): State<AppState>,
) -> Result<impl IntoResponse, AppError> {
    let claims = verify_session_token(&query.token, &state.config)?;
    let user_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| AppError::Unauthorized("Invalid token subject".into()))?;
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state, user_id)))
}

async fn handle_socket(socket: WebSocket, state: AppState, user_id: Uuid) {
    let (conn_id, mut rx) = state.realtime.register(user_id);
    let (mut sender, mut receiver) = socket.split();

    let write_task = tokio::spawn(async move {
        while let Some(payload) = rx.recv().await {
            if sender
                .send(Message::Text((*payload).clone().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    while let Some(Ok(frame)) = receiver.next().await {
        match frame {
            Message::Text(raw) => {
                if let Ok(inbound) = serde_json::from_str::<WsInboundMessage>(&raw) {
                    if inbound.msg_type == "chat_message" {
                        if let (Some(to_guid), Some(text)) = (inbound.to_guid, inbound.text) {
                            let client_msg_id = inbound.client_msg_id.clone();
                            let evt = ChatMessageEvent {
                                from_guid: user_id,
                                to_guid,
                                client_msg_id: client_msg_id.clone(),
                                text,
                                time: inbound.time.unwrap_or_else(|| "now".into()),
                                date_iso: inbound.date_iso.unwrap_or_default(),
                                sender_name: inbound.sender_name.unwrap_or_else(|| "User".into()),
                                sender_handle: inbound.sender_handle.unwrap_or_default(),
                            };
                            if let Some(payload) = serialize_event("chat_message", evt) {
                                state.realtime.send_to_user(to_guid, Arc::clone(&payload));
                                if to_guid != user_id {
                                    state.realtime.send_to_user(user_id, payload);
                                }
                            }
                            if let Some(ack) = serialize_event(
                                "message_delivered",
                                MessageDeliveredEvent {
                                    to_guid,
                                    client_msg_id,
                                },
                            ) {
                                state.realtime.send_to_user(user_id, ack);
                            }
                        }
                    } else if inbound.msg_type == "message_read" {
                        if let Some(to_guid) = inbound.to_guid {
                            if let Some(evt) = serialize_event(
                                "message_read",
                                MessageReadEvent { from_guid: user_id },
                            ) {
                                state.realtime.send_to_user(to_guid, evt);
                            }
                        }
                    } else if inbound.msg_type == "ping" {
                        if let Some(pong) = serialize_event("pong", serde_json::json!({})) {
                            state.realtime.send_to_user(user_id, pong);
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    write_task.abort();
    state.realtime.unregister(user_id, conn_id);
}

pub fn router() -> Router<AppState> {
    Router::new().route("/ws", get(handle_ws_upgrade))
}
