-- User-generated topic scaffolds and solved workspace archives stored in MinIO

CREATE TABLE IF NOT EXISTS saved_workspaces (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    topic_slug TEXT NOT NULL,
    topic_category TEXT NOT NULL,
    title TEXT NOT NULL,
    language TEXT NOT NULL,
    difficulty TEXT NOT NULL,
    generator_cli TEXT NOT NULL,
    base_commit_sha TEXT NOT NULL,
    starter_bundle_key TEXT NOT NULL,
    starter_bundle_sha256 TEXT NOT NULL,
    solution_bundle_key TEXT,
    solution_bundle_sha256 TEXT,
    unified_patch TEXT,
    provenance_json JSONB,
    tests_passed BOOLEAN,
    status TEXT NOT NULL DEFAULT 'scaffolded',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_saved_workspaces_user_updated
    ON saved_workspaces (user_id, updated_at DESC);
