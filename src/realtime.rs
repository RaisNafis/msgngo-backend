use crate::services::auth_service::{get_me, list_bots, BotProfile, UserProfile};
use crate::state::AppState;
use dashmap::{DashMap, DashSet};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Clone)]
struct ConnectionEntry {
    conn_id: u64,
    tx: mpsc::Sender<Arc<String>>,
}

/// Lock-free, sharded WebSocket connection hub with bounded per-client channels
/// and Arc<String> zero-copy fan-out for high concurrency.
pub struct RealtimeHub {
    connections: DashMap<Uuid, Vec<ConnectionEntry>>,
    pending_deliveries: DashMap<Uuid, Vec<Arc<String>>>,
    notified_delivery_acks: DashSet<String>,
    next_conn_id: AtomicU64,
}

impl Default for RealtimeHub {
    fn default() -> Self {
        Self {
            connections: DashMap::new(),
            pending_deliveries: DashMap::new(),
            notified_delivery_acks: DashSet::new(),
            next_conn_id: AtomicU64::new(1),
        }
    }
}

impl RealtimeHub {
    pub fn register(&self, user_id: Uuid) -> (u64, mpsc::Receiver<Arc<String>>) {
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(128);
        self.connections
            .entry(user_id)
            .or_default()
            .push(ConnectionEntry { conn_id, tx });
        (conn_id, rx)
    }

    pub fn unregister(&self, user_id: Uuid, conn_id: u64) {
        if let Some(mut list) = self.connections.get_mut(&user_id) {
            list.retain(|c| c.conn_id != conn_id);
            if list.is_empty() {
                drop(list);
                self.connections.remove_if(&user_id, |_, v| v.is_empty());
            }
        }
    }

    pub fn send_to_user(&self, user_id: Uuid, payload: Arc<String>) -> bool {
        let mut sent = false;
        if let Some(list) = self.connections.get(&user_id) {
            for entry in list.iter() {
                if entry.tx.try_send(Arc::clone(&payload)).is_ok() {
                    sent = true;
                }
            }
        }
        sent
    }

    pub fn deliver_or_queue(&self, user_id: Uuid, payload: Arc<String>) -> bool {
        if self.send_to_user(user_id, Arc::clone(&payload)) {
            return true;
        }
        let mut queue = self.pending_deliveries.entry(user_id).or_default();
        if queue.len() >= 500 {
            queue.remove(0);
        }
        queue.push(payload);
        false
    }

    pub fn drain_pending(&self, user_id: Uuid) -> Vec<Arc<String>> {
        self.pending_deliveries
            .remove(&user_id)
            .map(|(_, list)| list)
            .unwrap_or_default()
    }

    pub fn peek_pending(&self, user_id: Uuid) -> Vec<Arc<String>> {
        self.pending_deliveries
            .get(&user_id)
            .map(|list| list.clone())
            .unwrap_or_default()
    }

    pub fn is_user_connected(&self, user_id: Uuid) -> bool {
        self.connections
            .get(&user_id)
            .is_some_and(|list| !list.is_empty())
    }

    pub fn mark_delivery_ack_sent(&self, msg_id: &str) -> bool {
        if self.notified_delivery_acks.len() > 5000 {
            self.notified_delivery_acks.clear();
        }
        self.notified_delivery_acks.insert(msg_id.to_string())
    }

    pub fn broadcast_all(&self, payload: Arc<String>) {
        for entry in self.connections.iter() {
            for conn in entry.value().iter() {
                let _ = conn.tx.try_send(Arc::clone(&payload));
            }
        }
    }

    pub fn connected_user_ids(&self) -> Vec<Uuid> {
        self.connections.iter().map(|e| *e.key()).collect()
    }
}

#[derive(Serialize)]
pub struct WsEventEnvelope<'a, T: Serialize> {
    #[serde(rename = "type")]
    pub event_type: &'a str,
    #[serde(flatten)]
    pub data: T,
}

#[derive(Serialize)]
pub struct BotsUpdatedData {
    pub bots: Vec<BotProfile>,
}

#[derive(Serialize)]
pub struct ProfileUpdatedData {
    pub user: UserProfile,
}

pub fn serialize_event<T: Serialize>(event_type: &str, data: T) -> Option<Arc<String>> {
    serde_json::to_string(&WsEventEnvelope { event_type, data })
        .ok()
        .map(Arc::new)
}

/// Lightweight background watcher that detects DB changes (e.g. direct edits in Supabase
/// Dashboard to `bot` or `users`) and pushes deltas over WebSocket
/// only when a change actually occurs.
pub fn spawn_db_change_watcher(state: AppState) {
    tokio::spawn(async move {
        let mut last_bots_json = String::new();
        let mut last_profiles: HashMap<Uuid, String> = HashMap::new();
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));

        loop {
            interval.tick().await;
            let active_users = state.realtime.connected_user_ids();
            if active_users.is_empty() {
                continue;
            }

            if let Ok(bots) = list_bots(&state).await {
                if let Ok(serialized) = serde_json::to_string(&bots) {
                    if !last_bots_json.is_empty() && serialized != last_bots_json {
                        if let Some(msg) = serialize_event("bots_updated", BotsUpdatedData { bots }) {
                            state.realtime.broadcast_all(msg);
                        }
                    }
                    last_bots_json = serialized;
                }
            }

            for uid in active_users {
                if let Ok(user) = get_me(&state, uid).await {
                    if let Ok(serialized) = serde_json::to_string(&user) {
                        let changed = last_profiles
                            .get(&uid)
                            .map(|prev| prev != &serialized)
                            .unwrap_or(false);
                        if changed {
                            if let Some(msg) =
                                serialize_event("profile_updated", ProfileUpdatedData { user: user.clone() })
                            {
                                state.realtime.send_to_user(uid, msg);
                            }
                            if let Some(peer_msg) =
                                serialize_event("peer_updated", ProfileUpdatedData { user })
                            {
                                state.realtime.broadcast_all(peer_msg);
                            }
                        }
                        last_profiles.insert(uid, serialized);
                    }
                }
            }
        }
    });
}
