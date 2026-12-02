use crate::config::AppConfig;
use crate::realtime::RealtimeHub;
use reqwest::Client;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: Option<PgPool>,
    pub config: AppConfig,
    pub http: Client,
    pub realtime: Arc<RealtimeHub>,
}

impl AppState {
    pub fn new(db: Option<PgPool>, config: AppConfig) -> Self {
        Self {
            db,
            config,
            http: Client::new(),
            realtime: Arc::new(RealtimeHub::default()),
        }
    }
}
