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

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me", get(handle_get_me).patch(handle_update_me))
        .route("/users", get(handle_list_users))
}
