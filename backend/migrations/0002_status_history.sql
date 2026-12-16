-- One row per status poll, for uptime/latency history. Pruned after 30 days.
CREATE TABLE device_status_history (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    at INTEGER NOT NULL,          -- unix seconds
    amt_state TEXT NOT NULL,
    power_state TEXT NOT NULL,    -- 'unknown' when AMT did not answer
    latency_ms INTEGER
);
CREATE INDEX idx_status_history ON device_status_history(device_id, at);
