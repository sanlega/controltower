-- Shown in "Mis sesiones": how and from what browser each session signed in.
ALTER TABLE sessions ADD COLUMN user_agent TEXT;
ALTER TABLE sessions ADD COLUMN method TEXT;
