-- Problem Catalog, Versioned MinIO Bundles, Assessment Sessions, and Submissions

CREATE TABLE IF NOT EXISTS problems (
    id UUID PRIMARY KEY,
    slug TEXT UNIQUE NOT NULL,
    title TEXT NOT NULL,
    archetype TEXT NOT NULL,
    primary_language TEXT NOT NULL,
    difficulty TEXT NOT NULL DEFAULT 'medium',
    published BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS problem_versions (
    id UUID PRIMARY KEY,
    problem_id UUID NOT NULL REFERENCES problems(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    base_commit_sha TEXT NOT NULL,
    time_limit_minutes INT NOT NULL,
    runtime_image TEXT NOT NULL,
    config JSONB NOT NULL DEFAULT '{}'::jsonb,
    candidate_bundle_key TEXT NOT NULL,
    candidate_bundle_sha256 TEXT NOT NULL,
    hidden_bundle_key TEXT NOT NULL,
    hidden_bundle_sha256 TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (problem_id, version)
);

CREATE TABLE IF NOT EXISTS sessions (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    problem_version_id UUID NOT NULL REFERENCES problem_versions(id) ON DELETE RESTRICT,
    mode TEXT NOT NULL,
    state TEXT NOT NULL,
    provenance_hmac_key_hex TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS submissions (
    id UUID PRIMARY KEY,
    session_id UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    unified_patch TEXT NOT NULL,
    patch_sha256 TEXT NOT NULL,
    provenance_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
