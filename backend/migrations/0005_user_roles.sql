-- Roles: admin (everything), operator (operate devices), viewer (read-only).
-- Existing users keep full access.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'admin';
