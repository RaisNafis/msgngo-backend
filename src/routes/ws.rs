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

#[derive(Clone, Deserialize, Serialize)]
struct WsImageAttachment {
    id: String,
    name: String,
    data_url: String,
}

#[derive(Deserialize)]
struct WsInboundMessage {
    #[serde(rename = "type")]
    msg_type: String,
    to_guid: Option<Uuid>,
    bot_guid: Option<Uuid>,
    client_msg_id: Option<String>,
    is_typing: Option<bool>,
    text: Option<String>,
    reply_sender: Option<String>,
    reply_text: Option<String>,
    caption: Option<String>,
    images: Option<Vec<WsImageAttachment>>,
    time: Option<String>,
    date_iso: Option<String>,
    sender_name: Option<String>,
    sender_handle: Option<String>,
}

#[derive(Serialize)]
struct ChatMediaEvent {
    from_guid: Uuid,
    to_guid: Uuid,
    client_msg_id: Option<String>,
    caption: String,
    images: Vec<WsImageAttachment>,
    time: String,
    date_iso: String,
    sender_name: String,
    sender_handle: String,
}

#[derive(Serialize)]
struct BotReplyEvent {
    peer_guid: Uuid,
    bot_guid: Uuid,
    text: String,
    time: String,
    date_iso: String,
    peer_name: String,
    peer_handle: String,
}

#[derive(Serialize)]
struct ChatMessageEvent {
    from_guid: Uuid,
    to_guid: Uuid,
    client_msg_id: Option<String>,
    text: String,
    reply_sender: Option<String>,
    reply_text: Option<String>,
    time: String,
    date_iso: String,
    sender_name: String,
    sender_handle: String,
}

#[derive(Serialize)]
struct MessageSentEvent {
    to_guid: Uuid,
    client_msg_id: Option<String>,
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

#[derive(Serialize)]
struct MessageDeletedEvent {
    from_guid: Uuid,
    to_guid: Uuid,
    client_msg_id: Option<String>,
}

#[derive(Serialize)]
struct TypingEvent {
    from_guid: Uuid,
    is_typing: bool,
}

#[derive(Serialize)]
struct PresenceSnapshotEvent {
    online_guids: Vec<Uuid>,
}

#[derive(Serialize)]
struct UserPresenceEvent {
    user_guid: Uuid,
    online: bool,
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

    for pending_payload in state.realtime.drain_pending(user_id) {
        state.realtime.send_to_user(user_id, pending_payload);
    }

    if let Some(snapshot) = serialize_event(
        "presence_snapshot",
        PresenceSnapshotEvent {
            online_guids: state.realtime.connected_user_ids(),
        },
    ) {
        state.realtime.send_to_user(user_id, snapshot);
    }
    if let Some(online_evt) = serialize_event(
        "user_presence",
        UserPresenceEvent {
            user_guid: user_id,
            online: true,
        },
    ) {
        state.realtime.broadcast_all(online_evt);
    }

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
                                reply_sender: inbound.reply_sender,
                                reply_text: inbound.reply_text,
                                time: inbound.time.unwrap_or_else(|| "now".into()),
                                date_iso: inbound.date_iso.unwrap_or_default(),
                                sender_name: inbound.sender_name.unwrap_or_else(|| "User".into()),
                                sender_handle: inbound.sender_handle.unwrap_or_default(),
                            };
                            if let Some(payload) = serialize_event("chat_message", evt) {
                                state.realtime.deliver_or_queue(to_guid, Arc::clone(&payload));
                                if to_guid != user_id {
                                    state.realtime.send_to_user(user_id, payload);
                                }
                            }
                            if let Some(ack) = serialize_event(
                                "message_sent",
                                MessageSentEvent {
                                    to_guid,
                                    client_msg_id,
                                },
                            ) {
                                state.realtime.send_to_user(user_id, ack);
                            }
                        }
                    } else if inbound.msg_type == "chat_media" {
                        if let (Some(to_guid), Some(images)) = (inbound.to_guid, inbound.images) {
                            let client_msg_id = inbound.client_msg_id.clone();
                            let evt = ChatMediaEvent {
                                from_guid: user_id,
                                to_guid,
                                client_msg_id: client_msg_id.clone(),
                                caption: inbound.caption.unwrap_or_default(),
                                images,
                                time: inbound.time.unwrap_or_else(|| "now".into()),
                                date_iso: inbound.date_iso.unwrap_or_default(),
                                sender_name: inbound.sender_name.unwrap_or_else(|| "User".into()),
                                sender_handle: inbound.sender_handle.unwrap_or_default(),
                            };
                            if let Some(payload) = serialize_event("chat_media", evt) {
                                state.realtime.deliver_or_queue(to_guid, Arc::clone(&payload));
                                if to_guid != user_id {
                                    state.realtime.send_to_user(user_id, payload);
                                }
                            }
                            if let Some(ack) = serialize_event(
                                "message_sent",
                                MessageSentEvent {
                                    to_guid,
                                    client_msg_id,
                                },
                            ) {
                                state.realtime.send_to_user(user_id, ack);
                            }
                        }
                    } else if inbound.msg_type == "bot_reply" {
                        if let (Some(bot_guid), Some(text)) = (inbound.bot_guid, inbound.text) {
                            let evt = BotReplyEvent {
                                peer_guid: user_id,
                                bot_guid,
                                text,
                                time: inbound.time.unwrap_or_else(|| "now".into()),
                                date_iso: inbound.date_iso.unwrap_or_default(),
                                peer_name: inbound.sender_name.unwrap_or_else(|| "User".into()),
                                peer_handle: inbound.sender_handle.unwrap_or_default(),
                            };
                            if let Some(payload) = serialize_event("bot_reply", evt) {
                                state.realtime.send_to_user(bot_guid, payload);
                            }
                        }
                    } else if inbound.msg_type == "typing" {
                        if let Some(to_guid) = inbound.to_guid {
                            if let Some(evt) = serialize_event(
                                "typing",
                                TypingEvent {
                                    from_guid: user_id,
                                    is_typing: inbound.is_typing.unwrap_or(false),
                                },
                            ) {
                                state.realtime.send_to_user(to_guid, evt);
                            }
                        }
                    } else if inbound.msg_type == "message_delivered_ack" {
                        if let Some(to_guid) = inbound.to_guid {
                            if let Some(evt) = serialize_event(
                                "message_delivered",
                                MessageDeliveredEvent {
                                    to_guid: user_id,
                                    client_msg_id: inbound.client_msg_id,
                                },
                            ) {
                                state.realtime.deliver_or_queue(to_guid, evt);
                            }
                        }
                    } else if inbound.msg_type == "message_read" {
                        if let Some(to_guid) = inbound.to_guid {
                            if let Some(evt) = serialize_event(
                                "message_read",
                                MessageReadEvent { from_guid: user_id },
                            ) {
                                state.realtime.deliver_or_queue(to_guid, evt);
                            }
                        }
                    } else if inbound.msg_type == "message_deleted" {
                        if let Some(to_guid) = inbound.to_guid {
                            if let Some(evt) = serialize_event(
                                "message_deleted",
                                MessageDeletedEvent {
                                    from_guid: user_id,
                                    to_guid,
                                    client_msg_id: inbound.client_msg_id,
                                },
                            ) {
                                state.realtime.deliver_or_queue(to_guid, Arc::clone(&evt));
                                if to_guid != user_id {
                                    state.realtime.send_to_user(user_id, evt);
                                }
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
    if !state.realtime.is_user_connected(user_id) {
        if let Some(offline_evt) = serialize_event(
            "user_presence",
            UserPresenceEvent {
                user_guid: user_id,
                online: false,
            },
        ) {
            state.realtime.broadcast_all(offline_evt);
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new().route("/ws", get(handle_ws_upgrade))
}
