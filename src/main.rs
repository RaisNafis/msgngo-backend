mod config;
mod db;
mod error;
mod middleware;
mod realtime;
mod routes;
mod services;
mod state;

use axum::routing::get;
use axum::Router;
use config::AppConfig;
use state::AppState;
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "messages_rust_backend=debug,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let cfg = AppConfig::from_env();
    let mut agent_child = if std::path::Path::new("agent-sdk/server.mjs").exists() {
        match std::process::Command::new("node")
            .arg("agent-sdk/server.mjs")
            .env("OPENCODE_PROVIDER_ID", &cfg.opencode_provider_id)
            .env("OPENCODE_MODEL_ID", &cfg.opencode_model_id)
            .env("AI_MODEL", &cfg.ai_model)
            .spawn()
        {
            Ok(child) => {
                tracing::info!("Spawned OpenCode Agent SDK bridge (agent-sdk/server.mjs)");
                Some(child)
            }
            Err(err) => {
                tracing::warn!("Could not spawn agent-sdk/server.mjs: {}", err);
                None
            }
        }
    } else {
        None
    };

    let pool = match db::init_pool(&cfg).await {
        Ok(p) => {
            if let Err(err) = db::run_migrations(&p).await {
                tracing::error!("Failed to run DB migrations: {}", err);
            } else {
                tracing::info!("PostgreSQL connected & migrations applied");
            }
            Some(p)
        }
        Err(err) => {
            tracing::warn!("PostgreSQL pool unavailable (starting without DB): {}", err);
            None
        }
    };

    let app_state = AppState::new(pool, cfg.clone());
    match services::auth_service::list_bots(&app_state).await {
        Ok(bots) => tracing::info!("Bot directory ready ({} bots)", bots.len()),
        Err(err) => tracing::warn!("Could not preload bot directory: {:?}", err),
    }
    realtime::spawn_db_change_watcher(app_state.clone());

    let app = Router::new()
        .route("/health", get(routes::health::health_check))
        .merge(routes::api_router())
        .layer(CompressionLayer::new())
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(app_state);

    let addr = cfg.addr();
    let listener = TcpListener::bind(&addr)
        .await
        .expect("Failed to bind TCP listener");

    tracing::info!("Messages Rust Backend listening on http://{}", addr);

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("Server error");

    if let Some(ref mut child) = agent_child {
        let _ = child.kill();
    }
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("Shutdown signal received, draining connections...");
}
