-- Supabase PostgreSQL users_settings table
CREATE TABLE IF NOT EXISTS users_settings (
  guid UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id UUID NOT NULL UNIQUE,
  theme VARCHAR(16) NOT NULL DEFAULT 'light' CHECK (theme IN ('dark', 'light')),
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_users_settings_user_id ON users_settings (user_id);
