-- Proctoring consent, metadata/anomaly events, and low-FPS snapshot index

CREATE TABLE IF NOT EXISTS proctor_events (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    event_kind TEXT NOT NULL, -- 'consent', 'sample', 'anomaly'
    severity TEXT,
    message TEXT,
    payload_json JSONB NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_proctor_events_ws_time
    ON proctor_events (workspace_id, recorded_at ASC);

CREATE TABLE IF NOT EXISTS proctor_snapshots (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    object_key TEXT NOT NULL,
    sha256_hex TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    display_count INT NOT NULL,
    active_app TEXT NOT NULL,
    active_window_title TEXT NOT NULL,
    captured_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_proctor_snapshots_ws_time
    ON proctor_snapshots (workspace_id, captured_at ASC);
