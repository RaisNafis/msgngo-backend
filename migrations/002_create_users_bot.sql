-- Supabase PostgreSQL bot table
CREATE TABLE IF NOT EXISTS bot (
  guid UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  username VARCHAR(64) NOT NULL UNIQUE,
  name VARCHAR(120) NOT NULL,
  email VARCHAR(255) NOT NULL UNIQUE,
  password TEXT NOT NULL,
  bot_type VARCHAR(16) NOT NULL CHECK (bot_type IN ('chat', 'agent')),
  badge VARCHAR(16) NOT NULL CHECK (badge IN ('blue', 'green')),
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_bot_username_lower ON bot (LOWER(username));
CREATE UNIQUE INDEX IF NOT EXISTS idx_bot_email_lower ON bot (LOWER(email));
