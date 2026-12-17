-- Network boot: per-image boot overrides, MAC → image assignments, and an event log.
CREATE TABLE pxe_profiles (
    image_id TEXT PRIMARY KEY REFERENCES media_images(id) ON DELETE CASCADE,
    mode TEXT NOT NULL,
    kernel TEXT NOT NULL DEFAULT '',
    initrds TEXT NOT NULL DEFAULT '',
    cmdline TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);

CREATE TABLE pxe_assignments (
    id TEXT PRIMARY KEY,
    mac TEXT NOT NULL UNIQUE,
    device_id TEXT REFERENCES devices(id) ON DELETE CASCADE,
    image_id TEXT NOT NULL REFERENCES media_images(id) ON DELETE CASCADE,
    once INTEGER NOT NULL DEFAULT 1,
    consumed_at TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE pxe_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    mac TEXT,
    ip TEXT,
    kind TEXT NOT NULL,
    detail TEXT NOT NULL
);
