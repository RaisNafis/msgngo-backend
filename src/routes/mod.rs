pub mod agent;
pub mod ai;
pub mod auth;
pub mod bots;
pub mod health;
pub mod me;
pub mod ws;

use crate::state::AppState;
use axum::Router;

pub fn api_router() -> Router<AppState> {
    let v1 = Router::new()
        .merge(health::router())
        .merge(auth::router())
        .merge(me::router())
        .merge(bots::router())
        .merge(ai::router())
        .merge(agent::router())
        .merge(ws::router());

    Router::new().nest("/api/v1", v1)
}
