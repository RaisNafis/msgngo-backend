use crate::error::AppError;
use crate::middleware::auth::AuthUser;
use crate::realtime::{serialize_event, ProfileUpdatedData, SettingsUpdatedData};
use crate::services::auth_service::{
    get_me, get_user_settings, update_me, upsert_user_theme, UpdateMeInput, UpdateThemeInput,
    UserProfile, UserSettings,
};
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
struct SettingsResponse {
    settings: UserSettings,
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
    Ok(Json(MeResponse { user }))
}

async fn handle_get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<SettingsResponse>, AppError> {
    let settings = get_user_settings(&state, auth.guid).await?;
    Ok(Json(SettingsResponse { settings }))
}

async fn handle_update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<UpdateThemeInput>,
) -> Result<Json<SettingsResponse>, AppError> {
    let settings = upsert_user_theme(&state, auth.guid, &payload.theme).await?;
    if let Some(msg) = serialize_event(
        "settings_updated",
        SettingsUpdatedData {
            theme: settings.theme.clone(),
        },
    ) {
        state.realtime.send_to_user(auth.guid, msg);
    }
    Ok(Json(SettingsResponse { settings }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me", get(handle_get_me).patch(handle_update_me))
        .route(
            "/me/settings",
            get(handle_get_settings).patch(handle_update_settings),
        )
}
