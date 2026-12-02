use crate::config::AppConfig;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::time::Duration;

pub async fn init_pool(cfg: &AppConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(cfg.db_max_connections)
        .min_connections(cfg.db_min_connections)
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        .connect(&cfg.database_url)
        .await
}

pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::Error> {
    let sql_users = include_str!("../migrations/001_create_users.sql");
    sqlx::raw_sql(sql_users).execute(pool).await?;
    let sql_bots = include_str!("../migrations/002_create_users_bot.sql");
    sqlx::raw_sql(sql_bots).execute(pool).await?;
    let sql_settings = include_str!("../migrations/003_create_users_settings.sql");
    sqlx::raw_sql(sql_settings).execute(pool).await?;
    Ok(())
}
