use crate::error::AppError;
use crate::middleware::auth::AuthUser;
use crate::realtime::{serialize_event, ProfileUpdatedData};
use crate::services::auth_service::{
    create_account, login, AuthResponse, CreateAccountInput, LoginInput,
};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
struct AuthSessionStatus {
    authenticated: bool,
    guid: Uuid,
    exp: usize,
}

async fn handle_create_account(
    State(state): State<AppState>,
    Json(payload): Json<CreateAccountInput>,
) -> Result<(StatusCode, Json<AuthResponse>), AppError> {
    let res = create_account(&state, payload).await?;
    if let Some(msg) = serialize_event(
        "user_created",
        ProfileUpdatedData {
            user: res.user.clone(),
        },
    ) {
        state.realtime.broadcast_all(msg);
    }
    Ok((StatusCode::CREATED, Json(res)))
}

async fn handle_login(
    State(state): State<AppState>,
    Json(payload): Json<LoginInput>,
) -> Result<Json<AuthResponse>, AppError> {
    let res = login(&state, payload).await?;
    Ok(Json(res))
}

async fn handle_auth_check(auth: AuthUser) -> Json<AuthSessionStatus> {
    Json(AuthSessionStatus {
        authenticated: true,
        guid: auth.guid,
        exp: auth.exp,
    })
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/create_account", post(handle_create_account))
        .route("/auth/create_account", post(handle_create_account))
        .route("/login", post(handle_login))
        .route("/auth/login", post(handle_login))
        .route("/auth", get(handle_auth_check))
}
