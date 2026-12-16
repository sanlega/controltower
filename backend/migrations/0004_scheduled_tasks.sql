-- Scheduled tasks: a bulk operation repeated weekly at a local time.
CREATE TABLE scheduled_tasks (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    action TEXT NOT NULL,          -- bulk op name: power.on, power.graceful_off, wol, status, ...
    device_ids TEXT NOT NULL,      -- JSON array
    group_id TEXT,                 -- resolved at run time
    time TEXT NOT NULL,            -- HH:MM in tz
    days TEXT NOT NULL,            -- JSON array of ISO weekdays (1 = Monday ... 7 = Sunday)
    tz TEXT NOT NULL,              -- IANA zone, e.g. Europe/Madrid
    enabled INTEGER NOT NULL DEFAULT 1,
    created_by TEXT,
    next_run INTEGER,              -- unix seconds
    last_run TEXT,
    last_operation_id TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL
);
