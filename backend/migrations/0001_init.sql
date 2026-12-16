-- AMT Control initial schema. Timestamps are UTC RFC 3339 strings.

CREATE TABLE users (
    id TEXT PRIMARY KEY,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE sessions (
    id TEXT PRIMARY KEY,               -- sha256(token); the raw token only lives in the cookie
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    csrf_token TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    ip TEXT,
    revoked INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_sessions_user ON sessions(user_id);

CREATE TABLE devices (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    username TEXT NOT NULL,
    wsman_port INTEGER NOT NULL DEFAULT 16992,
    redirection_port INTEGER NOT NULL DEFAULT 16994,
    tls INTEGER NOT NULL DEFAULT 0,
    kvm_transport TEXT NOT NULL DEFAULT 'intel',   -- intel | rfb
    keyboard_layout TEXT NOT NULL DEFAULT 'physical',
    amt_version TEXT,
    model TEXT,
    notes TEXT NOT NULL DEFAULT '',
    settings TEXT NOT NULL DEFAULT '{}',
    source TEXT NOT NULL DEFAULT 'panel',          -- panel | env
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX idx_devices_name ON devices(name);

CREATE TABLE device_credentials (
    device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    password_enc BLOB NOT NULL,
    rfb_password_enc BLOB,
    updated_at TEXT NOT NULL
);

CREATE TABLE device_capabilities (
    device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    data TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE device_inventory (
    device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    data TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE device_status (
    device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    amt_state TEXT NOT NULL DEFAULT 'unknown',     -- online | offline | timeout | auth_failed | protocol_error | incompatible | unknown
    power_state TEXT NOT NULL DEFAULT 'unknown',
    available_actions TEXT NOT NULL DEFAULT '[]',
    error_message TEXT,
    latency_ms INTEGER,
    last_poll_at TEXT,
    last_ok_at TEXT
);

CREATE TABLE device_groups (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    color TEXT NOT NULL DEFAULT '#22d3ee',
    created_at TEXT NOT NULL
);

CREATE TABLE device_group_members (
    group_id TEXT NOT NULL REFERENCES device_groups(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, device_id)
);
CREATE INDEX idx_group_members_device ON device_group_members(device_id);

CREATE TABLE device_tags (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE device_tag_members (
    tag_id TEXT NOT NULL REFERENCES device_tags(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    PRIMARY KEY (tag_id, device_id)
);
CREATE INDEX idx_tag_members_device ON device_tag_members(device_id);

CREATE TABLE remote_sessions (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    kind TEXT NOT NULL,                -- kvm | sol
    status TEXT NOT NULL,              -- pending | active | closed | failed
    transport TEXT,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    end_reason TEXT
);
CREATE INDEX idx_remote_sessions_device ON remote_sessions(device_id, status);

CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    username TEXT,
    device_id TEXT,
    device_name TEXT,
    action TEXT NOT NULL,
    result TEXT NOT NULL,              -- success | failure | accepted
    error_code TEXT,
    correlation_id TEXT NOT NULL,
    details TEXT
);
CREATE INDEX idx_audit_ts ON audit_events(ts);
CREATE INDEX idx_audit_device ON audit_events(device_id);
CREATE INDEX idx_audit_correlation ON audit_events(correlation_id);

CREATE TABLE bulk_operations (
    id TEXT PRIMARY KEY,
    username TEXT,
    operation TEXT NOT NULL,
    params TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL,              -- running | completed
    total INTEGER NOT NULL,
    succeeded INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE bulk_operation_results (
    operation_id TEXT NOT NULL REFERENCES bulk_operations(id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    device_name TEXT,
    status TEXT NOT NULL,              -- pending | running | success | failure
    error_code TEXT,
    message TEXT,
    finished_at TEXT,
    PRIMARY KEY (operation_id, device_id)
);

CREATE TABLE media_images (
    id TEXT PRIMARY KEY,
    filename TEXT NOT NULL,
    stored_name TEXT NOT NULL UNIQUE,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE media_mounts (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    image_id TEXT NOT NULL REFERENCES media_images(id),
    status TEXT NOT NULL,              -- starting | active | stopped | failed
    started_at TEXT NOT NULL,
    ended_at TEXT,
    error TEXT
);
CREATE INDEX idx_media_mounts_device ON media_mounts(device_id, status);

CREATE TABLE app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
