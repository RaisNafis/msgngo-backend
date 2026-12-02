use std::env;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub db_max_connections: u32,
    pub db_min_connections: u32,
    pub supabase_url: String,
    pub supabase_secret_key: String,
    pub jwt_secret: String,
    pub jwt_expires_hours: u64,
    pub ai_api_url: String,
    pub ai_model: String,
    pub ai_api_key: String,
    pub opencode_provider_id: String,
    pub opencode_model_id: String,
    pub opencode_agent_url: String,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let host = env::var("SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".into());
        let port = env::var("SERVER_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);
        let database_url = env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/messages_db".into());
        let db_max_connections = env::var("DB_MAX_CONNECTIONS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(20);
        let db_min_connections = env::var("DB_MIN_CONNECTIONS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(2);
        let supabase_url = env::var("SUPABASE_URL").unwrap_or_default().trim_end_matches('/').to_string();
        let supabase_secret_key = env::var("SUPABASE_SECRET_KEY").unwrap_or_default();
        let jwt_secret = env::var("JWT_SECRET")
            .unwrap_or_else(|_| "msgngo-dev-jwt-secret-change-me".into());
        let jwt_expires_hours = env::var("JWT_EXPIRES_HOURS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(168);
        let ai_api_url = env::var("AI_API_URL")
            .unwrap_or_else(|_| "http://localhost:20128/v1/chat/completions".into());
        let ai_model = env::var("AI_MODEL")
            .unwrap_or_else(|_| "cx/gpt-5.6-luna".into());
        let ai_api_key = env::var("AI_API_KEY").unwrap_or_default();
        let opencode_provider_id = env::var("OPENCODE_PROVIDER_ID")
            .unwrap_or_else(|_| "9router".into());
        let opencode_model_id = env::var("OPENCODE_MODEL_ID")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| ai_model.clone());
        let opencode_agent_url = env::var("OPENCODE_AGENT_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8081/chat/stream".into());

        Self {
            host,
            port,
            database_url,
            db_max_connections,
            db_min_connections,
            supabase_url,
            supabase_secret_key,
            jwt_secret,
            jwt_expires_hours,
            ai_api_url,
            ai_model,
            ai_api_key,
            opencode_provider_id,
            opencode_model_id,
            opencode_agent_url,
        }
    }

    pub fn addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}
