use crate::config::AppConfig;
use crate::error::AppError;
use crate::middleware::auth::sign_session_token;
use crate::state::AppState;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct UserProfile {
    pub guid: Uuid,
    pub username: String,
    pub name: String,
    pub email: String,
    pub about: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct BotProfile {
    pub guid: Uuid,
    pub username: String,
    pub name: String,
    pub email: String,
    pub bot_type: String,
    #[allow(dead_code)]
    pub badge: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, FromRow)]
struct BotAuthRow {
    pub guid: Uuid,
    pub username: String,
    pub name: String,
    pub email: String,
    pub password: String,
    pub bot_type: String,
    #[allow(dead_code)]
    pub badge: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, FromRow)]
struct UserAuthRow {
    pub guid: Uuid,
    pub username: String,
    pub name: String,
    pub password: String,
    pub email: String,
    pub about: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAccountInput {
    pub name: String,
    pub username: String,
    pub email: String,
    pub password: String,
    pub about: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginInput {
    pub identifier: Option<String>,
    pub email: Option<String>,
    pub username: Option<String>,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateMeInput {
    pub name: Option<String>,
    pub username: Option<String>,
    pub email: Option<String>,
    pub about: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user: UserProfile,
}

fn normalize_username(raw: &str) -> String {
    raw.trim().trim_start_matches('@').to_lowercase()
}

fn normalize_email(raw: &str) -> String {
    raw.trim().to_lowercase()
}

fn map_db_error(err: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db_err) = &err {
        if db_err.code().as_deref() == Some("23505") {
            let detail = db_err.message().to_lowercase();
            if detail.contains("email") {
                return AppError::Conflict("Email is already registered".into());
            }
            if detail.contains("username") {
                return AppError::Conflict("Username is already taken".into());
            }
            return AppError::Conflict("Account already exists".into());
        }
    }
    AppError::Internal(format!("Database error: {err}"))
}

fn map_supabase_error(status: reqwest::StatusCode, body: &str) -> AppError {
    let lower = body.to_lowercase();
    if status == reqwest::StatusCode::CONFLICT || lower.contains("23505") || lower.contains("duplicate key") {
        if lower.contains("email") {
            return AppError::Conflict("Email is already registered".into());
        }
        if lower.contains("username") {
            return AppError::Conflict("Username is already taken".into());
        }
        return AppError::Conflict("Account already exists".into());
    }
    if lower.contains("pgrst205") || lower.contains("could not find the table") {
        return AppError::ServiceUnavailable(
            "Table 'users' not found in Supabase. Run migrations/001_create_users.sql in Supabase SQL Editor.".into(),
        );
    }
    AppError::Upstream(format!("Supabase error ({status}): {body}"))
}

fn has_supabase(cfg: &AppConfig) -> bool {
    !cfg.supabase_url.is_empty() && !cfg.supabase_secret_key.is_empty()
}

async fn hash_password(password: String) -> Result<String, AppError> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AppError::Internal(format!("Password hash failed: {e}")))
    })
    .await
    .map_err(|e| AppError::Internal(format!("Task join error: {e}")))?
}

async fn verify_password(password: String, hash: String) -> Result<bool, AppError> {
    tokio::task::spawn_blocking(move || {
        let parsed = PasswordHash::new(&hash)
            .map_err(|e| AppError::Internal(format!("Invalid stored password hash: {e}")))?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Task join error: {e}")))?
}

pub async fn create_account(
    state: &AppState,
    input: CreateAccountInput,
) -> Result<AuthResponse, AppError> {
    let name = input.name.trim().to_string();
    let username = normalize_username(&input.username);
    let email = normalize_email(&input.email);
    let about = input
        .about
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "A little closer, wherever you are.".to_string());

    if name.is_empty() {
        return Err(AppError::BadRequest("Name is required".into()));
    }
    if username.len() < 3 {
        return Err(AppError::BadRequest(
            "Username must be at least 3 characters".into(),
        ));
    }
    if !email.contains('@') || !email.contains('.') {
        return Err(AppError::BadRequest("Valid email is required".into()));
    }
    if input.password.len() < 8 {
        return Err(AppError::BadRequest(
            "Password must be at least 8 characters".into(),
        ));
    }

    let password_hash = hash_password(input.password).await?;

    let user = if let Some(pool) = &state.db {
        insert_user_pg(pool, &username, &name, &password_hash, &email, &about).await?
    } else if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users", state.config.supabase_url);
        let res = state
            .http
            .post(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .header("Prefer", "return=representation")
            .json(&json!({
                "username": username,
                "name": name,
                "password": password_hash,
                "email": email,
                "about": about,
            }))
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserProfile> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        rows.into_iter()
            .next()
            .ok_or_else(|| AppError::Internal("Empty user returned from Supabase".into()))?
    } else {
        return Err(AppError::ServiceUnavailable(
            "Database is not connected".into(),
        ));
    };

    if let Err(err) = upsert_user_theme(state, user.guid, "light").await {
        tracing::warn!("Could not initialize users_settings for {}: {:?}", user.guid, err);
    }

    let token = sign_session_token(user.guid, &state.config)?;
    Ok(AuthResponse { token, user })
}

async fn insert_user_pg(
    pool: &PgPool,
    username: &str,
    name: &str,
    password_hash: &str,
    email: &str,
    about: &str,
) -> Result<UserProfile, AppError> {
    sqlx::query_as::<_, UserProfile>(
        r#"
        INSERT INTO users (username, name, password, email, about)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING guid, username, name, email, about, created_at, updated_at
        "#,
    )
    .bind(username)
    .bind(name)
    .bind(password_hash)
    .bind(email)
    .bind(about)
    .fetch_one(pool)
    .await
    .map_err(map_db_error)
}

pub async fn login(state: &AppState, input: LoginInput) -> Result<AuthResponse, AppError> {
    let raw_id = input
        .identifier
        .or(input.email)
        .or(input.username)
        .unwrap_or_default();
    let identifier = raw_id.trim().trim_start_matches('@').to_lowercase();

    if identifier.is_empty() || input.password.is_empty() {
        return Err(AppError::BadRequest(
            "Email/username and password are required".into(),
        ));
    }

    let row = if let Some(pool) = &state.db {
        let user_row = sqlx::query_as::<_, UserAuthRow>(
            r#"
            SELECT guid, username, name, password, email, about, created_at, updated_at
            FROM users
            WHERE LOWER(email) = $1 OR LOWER(username) = $1
            LIMIT 1
            "#,
        )
        .bind(&identifier)
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")))?;

        match user_row {
            Some(r) => r,
            None => {
                let bot_row = sqlx::query_as::<_, BotAuthRow>(
                    r#"
                    SELECT guid, username, name, email, password, bot_type, badge, created_at, updated_at
                    FROM bot
                    WHERE LOWER(email) = $1 OR LOWER(username) = $1
                    LIMIT 1
                    "#,
                )
                .bind(&identifier)
                .fetch_optional(pool)
                .await
                .map_err(|e| AppError::Internal(format!("Database error: {e}")))?
                .ok_or_else(|| AppError::Unauthorized("Invalid credentials".into()))?;

                UserAuthRow {
                    guid: bot_row.guid,
                    username: bot_row.username,
                    name: bot_row.name,
                    password: bot_row.password,
                    email: bot_row.email,
                    about: format!("Bot ({})", bot_row.bot_type),
                    created_at: bot_row.created_at,
                    updated_at: bot_row.updated_at,
                }
            }
        }
    } else if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users", state.config.supabase_url);
        let filter = format!("(email.eq.{identifier},username.eq.{identifier})");
        let res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("or", filter.as_str()),
                ("select", "guid,username,name,password,email,about,created_at,updated_at"),
                ("limit", "1"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserAuthRow> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        match rows.into_iter().next() {
            Some(r) => r,
            None => {
                let bot_url = format!("{}/rest/v1/bot", state.config.supabase_url);
                let bot_res = state
                    .http
                    .get(&bot_url)
                    .header("apikey", &state.config.supabase_secret_key)
                    .query(&[
                        ("or", filter.as_str()),
                        ("select", "guid,username,name,email,password,bot_type,badge,created_at,updated_at"),
                        ("limit", "1"),
                    ])
                    .send()
                    .await
                    .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;
                let b_status = bot_res.status();
                let b_body = bot_res.text().await.unwrap_or_default();
                if !b_status.is_success() {
                    return Err(map_supabase_error(b_status, &b_body));
                }
                let bots: Vec<BotAuthRow> = serde_json::from_str(&b_body)
                    .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
                let b = bots
                    .into_iter()
                    .next()
                    .ok_or_else(|| AppError::Unauthorized("Invalid credentials".into()))?;
                UserAuthRow {
                    guid: b.guid,
                    username: b.username,
                    name: b.name,
                    password: b.password,
                    email: b.email,
                    about: format!("Bot ({})", b.bot_type),
                    created_at: b.created_at,
                    updated_at: b.updated_at,
                }
            }
        }
    } else {
        return Err(AppError::ServiceUnavailable(
            "Database is not connected".into(),
        ));
    };

    let valid = verify_password(input.password, row.password).await?;
    if !valid {
        return Err(AppError::Unauthorized("Invalid credentials".into()));
    }

    let user = UserProfile {
        guid: row.guid,
        username: row.username,
        name: row.name,
        email: row.email,
        about: row.about,
        created_at: row.created_at,
        updated_at: row.updated_at,
    };

    if let Err(err) = get_user_settings(state, user.guid).await {
        tracing::warn!("Could not ensure users_settings for {}: {:?}", user.guid, err);
    }

    let token = sign_session_token(user.guid, &state.config)?;
    Ok(AuthResponse { token, user })
}

pub async fn get_me(state: &AppState, guid: Uuid) -> Result<UserProfile, AppError> {
    if let Some(pool) = &state.db {
        if let Some(user) = sqlx::query_as::<_, UserProfile>(
            r#"
            SELECT guid, username, name, email, about, created_at, updated_at
            FROM users
            WHERE guid = $1
            "#,
        )
        .bind(guid)
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")))?
        {
            return Ok(user);
        }

        if let Some(bot) = sqlx::query_as::<_, BotProfile>(
            r#"
            SELECT guid, username, name, email, bot_type, badge, created_at, updated_at
            FROM bot
            WHERE guid = $1
            "#,
        )
        .bind(guid)
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")))?
        {
            return Ok(UserProfile {
                guid: bot.guid,
                username: bot.username,
                name: bot.name,
                email: bot.email,
                about: format!("Bot ({})", bot.bot_type),
                created_at: bot.created_at,
                updated_at: bot.updated_at,
            });
        }
        return Err(AppError::NotFound("User not found".into()));
    }

    if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users", state.config.supabase_url);
        let guid_eq = format!("eq.{guid}");
        let res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("guid", guid_eq.as_str()),
                ("select", "guid,username,name,email,about,created_at,updated_at"),
                ("limit", "1"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserProfile> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        if let Some(user) = rows.into_iter().next() {
            return Ok(user);
        }

        let bot_url = format!("{}/rest/v1/bot", state.config.supabase_url);
        let bot_res = state
            .http
            .get(&bot_url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("guid", guid_eq.as_str()),
                ("select", "guid,username,name,email,bot_type,badge,created_at,updated_at"),
                ("limit", "1"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let b_status = bot_res.status();
        let b_body = bot_res.text().await.unwrap_or_default();
        if !b_status.is_success() {
            return Err(map_supabase_error(b_status, &b_body));
        }
        let bots: Vec<BotProfile> = serde_json::from_str(&b_body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        if let Some(bot) = bots.into_iter().next() {
            return Ok(UserProfile {
                guid: bot.guid,
                username: bot.username,
                name: bot.name,
                email: bot.email,
                about: format!("Bot ({})", bot.bot_type),
                created_at: bot.created_at,
                updated_at: bot.updated_at,
            });
        }
        return Err(AppError::NotFound("User not found".into()));
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}

pub async fn list_bots(state: &AppState) -> Result<Vec<BotProfile>, AppError> {
    if let Some(pool) = &state.db {
        return sqlx::query_as::<_, BotProfile>(
            r#"
            SELECT guid, username, name, email, bot_type, badge, created_at, updated_at
            FROM bot
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")));
    }

    if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/bot", state.config.supabase_url);
        let res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("select", "guid,username,name,email,bot_type,badge,created_at,updated_at"),
                ("order", "created_at.asc"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let mut bots: Vec<BotProfile> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        if bots.is_empty() {
            bots = seed_default_bots_supabase(state).await?;
        }
        return Ok(bots);
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}

async fn seed_default_bots_supabase(state: &AppState) -> Result<Vec<BotProfile>, AppError> {
    let alex_pw = hash_password("AlexBot123!".into()).await?;
    let rais_pw = hash_password("RaisAgent123!".into()).await?;
    let url = format!("{}/rest/v1/bot", state.config.supabase_url);
    let res = state
        .http
        .post(&url)
        .header("apikey", &state.config.supabase_secret_key)
        .header("Prefer", "return=representation,resolution=ignore-duplicates")
        .json(&json!([
            {
                "username": "alexmorgan",
                "name": "Alex Morgan",
                "email": "alex@messages.app",
                "password": alex_pw,
                "bot_type": "chat",
                "badge": "blue"
            },
            {
                "username": "raisagent",
                "name": "Rais Agent",
                "email": "raisagent@messages.app",
                "password": rais_pw,
                "bot_type": "agent",
                "badge": "green"
            }
        ]))
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("Supabase seed failed: {e}")))?;
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(map_supabase_error(status, &body));
    }
    serde_json::from_str(&body)
        .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))
}

pub async fn update_me(
    state: &AppState,
    guid: Uuid,
    input: UpdateMeInput,
) -> Result<UserProfile, AppError> {
    let next_name = input.name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let next_username = input
        .username
        .map(|s| normalize_username(&s))
        .filter(|s| !s.is_empty());
    let next_email = input
        .email
        .map(|s| normalize_email(&s))
        .filter(|s| !s.is_empty());
    let next_about = input.about.map(|s| s.trim().to_string());

    if let Some(ref u) = next_username {
        if u.len() < 3 {
            return Err(AppError::BadRequest(
                "Username must be at least 3 characters".into(),
            ));
        }
    }
    if let Some(ref em) = next_email {
        if !em.contains('@') || !em.contains('.') {
            return Err(AppError::BadRequest("Valid email is required".into()));
        }
    }

    if let Some(pool) = &state.db {
        return sqlx::query_as::<_, UserProfile>(
            r#"
            UPDATE users
            SET
                name = COALESCE($2, name),
                username = COALESCE($3, username),
                email = COALESCE($4, email),
                about = COALESCE($5, about),
                updated_at = NOW()
            WHERE guid = $1
            RETURNING guid, username, name, email, about, created_at, updated_at
            "#,
        )
        .bind(guid)
        .bind(next_name)
        .bind(next_username)
        .bind(next_email)
        .bind(next_about)
        .fetch_optional(pool)
        .await
        .map_err(map_db_error)?
        .ok_or_else(|| AppError::NotFound("User not found".into()));
    }

    if has_supabase(&state.config) {
        let mut patch = serde_json::Map::new();
        if let Some(v) = next_name {
            patch.insert("name".into(), json!(v));
        }
        if let Some(v) = next_username {
            patch.insert("username".into(), json!(v));
        }
        if let Some(v) = next_email {
            patch.insert("email".into(), json!(v));
        }
        if let Some(v) = next_about {
            patch.insert("about".into(), json!(v));
        }
        patch.insert("updated_at".into(), json!(Utc::now().to_rfc3339()));

        let url = format!("{}/rest/v1/users", state.config.supabase_url);
        let guid_eq = format!("eq.{guid}");
        let res = state
            .http
            .patch(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .header("Prefer", "return=representation")
            .query(&[
                ("guid", guid_eq.as_str()),
                ("select", "guid,username,name,email,about,created_at,updated_at"),
            ])
            .json(&serde_json::Value::Object(patch))
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserProfile> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        return rows
            .into_iter()
            .next()
            .ok_or_else(|| AppError::NotFound("User not found".into()));
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}

#[derive(Debug, Serialize, Deserialize, FromRow, Clone)]
pub struct UserSettings {
    pub guid: Uuid,
    pub user_id: Uuid,
    pub theme: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateThemeInput {
    pub theme: String,
}

pub async fn get_user_settings(state: &AppState, user_id: Uuid) -> Result<UserSettings, AppError> {
    if let Some(pool) = &state.db {
        if let Some(row) = sqlx::query_as::<_, UserSettings>(
            r#"
            SELECT guid, user_id, theme, created_at, updated_at
            FROM users_settings
            WHERE user_id = $1
            "#,
        )
        .bind(user_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")))?
        {
            return Ok(row);
        }

        return sqlx::query_as::<_, UserSettings>(
            r#"
            INSERT INTO users_settings (user_id, theme)
            VALUES ($1, 'light')
            ON CONFLICT (user_id) DO UPDATE SET updated_at = NOW()
            RETURNING guid, user_id, theme, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")));
    }

    if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users_settings", state.config.supabase_url);
        let user_eq = format!("eq.{user_id}");
        let res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("user_id", user_eq.as_str()),
                ("select", "guid,user_id,theme,created_at,updated_at"),
                ("limit", "1"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserSettings> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        if let Some(settings) = rows.into_iter().next() {
            return Ok(settings);
        }
        return upsert_user_theme(state, user_id, "light").await;
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}

pub async fn upsert_user_theme(
    state: &AppState,
    user_id: Uuid,
    raw_theme: &str,
) -> Result<UserSettings, AppError> {
    let theme = raw_theme.trim().to_ascii_lowercase();
    if theme != "dark" && theme != "light" {
        return Err(AppError::BadRequest(
            "Theme must be either 'dark' or 'light'".into(),
        ));
    }

    if let Some(pool) = &state.db {
        return sqlx::query_as::<_, UserSettings>(
            r#"
            INSERT INTO users_settings (user_id, theme)
            VALUES ($1, $2)
            ON CONFLICT (user_id)
            DO UPDATE SET theme = EXCLUDED.theme, updated_at = NOW()
            RETURNING guid, user_id, theme, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(&theme)
        .fetch_one(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")));
    }

    if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users_settings", state.config.supabase_url);
        let user_eq = format!("eq.{user_id}");
        let existing_res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("user_id", user_eq.as_str()),
                ("select", "guid"),
                ("limit", "1"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let existing_status = existing_res.status();
        let existing_body = existing_res.text().await.unwrap_or_default();
        if !existing_status.is_success() {
            return Err(map_supabase_error(existing_status, &existing_body));
        }
        let existing_rows: Vec<serde_json::Value> = serde_json::from_str(&existing_body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;

        let res = if existing_rows.is_empty() {
            state
                .http
                .post(&url)
                .header("apikey", &state.config.supabase_secret_key)
                .header("Prefer", "return=representation")
                .json(&json!({
                    "user_id": user_id,
                    "theme": theme
                }))
                .send()
                .await
                .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?
        } else {
            state
                .http
                .patch(&url)
                .header("apikey", &state.config.supabase_secret_key)
                .header("Prefer", "return=representation")
                .query(&[
                    ("user_id", user_eq.as_str()),
                    ("select", "guid,user_id,theme,created_at,updated_at"),
                ])
                .json(&json!({
                    "theme": theme,
                    "updated_at": Utc::now()
                }))
                .send()
                .await
                .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?
        };

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        let rows: Vec<UserSettings> = serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")))?;
        return rows
            .into_iter()
            .next()
            .ok_or_else(|| AppError::Internal("Failed to save user settings".into()));
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}

pub async fn list_users(state: &AppState) -> Result<Vec<UserProfile>, AppError> {
    if let Some(pool) = &state.db {
        return sqlx::query_as::<_, UserProfile>(
            r#"
            SELECT guid, username, name, email, about, created_at, updated_at
            FROM users
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(pool)
        .await
        .map_err(|e| AppError::Internal(format!("Database error: {e}")));
    }

    if has_supabase(&state.config) {
        let url = format!("{}/rest/v1/users", state.config.supabase_url);
        let res = state
            .http
            .get(&url)
            .header("apikey", &state.config.supabase_secret_key)
            .query(&[
                ("select", "guid,username,name,email,about,created_at,updated_at"),
                ("order", "created_at.asc"),
            ])
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("Supabase request failed: {e}")))?;

        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(map_supabase_error(status, &body));
        }
        return serde_json::from_str(&body)
            .map_err(|e| AppError::Internal(format!("Invalid Supabase response: {e}")));
    }

    Err(AppError::ServiceUnavailable(
        "Database is not connected".into(),
    ))
}
