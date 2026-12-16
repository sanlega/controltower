-- Notification channels (ntfy, Telegram, webhook). Secrets are AES-256-GCM encrypted (AAD notify:<id>).
CREATE TABLE notification_channels (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,            -- ntfy | telegram | webhook
    name TEXT NOT NULL,
    target TEXT NOT NULL,          -- ntfy topic URL, Telegram chat_id or webhook URL
    secret_enc BLOB,               -- access token / bot token
    events TEXT NOT NULL,          -- JSON array of event names
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);
