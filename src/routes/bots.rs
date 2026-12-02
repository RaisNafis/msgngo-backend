use crate::error::AppError;
use crate::services::auth_service::{list_bots, BotProfile};
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

#[derive(Serialize)]
struct BotsResponse {
    bots: Vec<BotProfile>,
}

async fn handle_list_bots(State(state): State<AppState>) -> Result<Json<BotsResponse>, AppError> {
    let bots = list_bots(&state).await?;
    Ok(Json(BotsResponse { bots }))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/bots", get(handle_list_bots))
}
