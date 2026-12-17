-- Tailscale login name (e.g. "alice@github") mapped to an app user.
ALTER TABLE users ADD COLUMN tailscale_login TEXT;
CREATE UNIQUE INDEX users_tailscale_login ON users(tailscale_login) WHERE tailscale_login IS NOT NULL;
