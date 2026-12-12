-- Initial Cobalt Control Plane authentication schema (PostgreSQL)

CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY,
    email TEXT UNIQUE NOT NULL,
    display_name TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS oauth_identities (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    provider_user_id TEXT NOT NULL,
    email TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (provider, provider_user_id)
);

CREATE TABLE IF NOT EXISTS refresh_tokens (
    id UUID PRIMARY KEY,
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT UNIQUE NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS b2b_invites (
    id UUID PRIMARY KEY,
    code TEXT UNIQUE NOT NULL,
    org_name TEXT NOT NULL,
    problem_id TEXT NOT NULL,
    candidate_email TEXT,
    expires_at TIMESTAMPTZ NOT NULL,
    redeemed_at TIMESTAMPTZ,
    redeemed_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Dev seed invite for immediate local testing of B2B Assessment entry
INSERT INTO b2b_invites (id, code, org_name, problem_id, candidate_email, expires_at)
VALUES (
    '00000000-0000-4000-8000-000000000001',
    'COBALT-TEAM-2026',
    'Cobalt Dev Org',
    'sample-concurrency-bug',
    NULL,
    NOW() + INTERVAL '1 year'
)
ON CONFLICT (code) DO NOTHING;
